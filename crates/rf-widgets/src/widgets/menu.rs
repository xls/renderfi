//! Menus: a `menu-bar` of `menu`s, and `context-menu`s.
//!
//! ```text
//! <menu-bar>
//!   <menu title="File" title-key="menu.file">
//!     <menu-item on-click="file.save" shortcut="Ctrl+S">Save</menu-item>
//!     <menu-separator/>
//!     <menu-item on-click="file.quit">Quit</menu-item>
//!   </menu>
//! </menu-bar>
//! <context-menu id="view-menu">
//!   <menu-item on-click="add.cube">Cube</menu-item>
//! </context-menu>
//! ```
//!
//! A click on a menu opens its items in a popup. While one is open,
//! moving the pointer over another menu of the bar opens that one, like
//! desktop apps. Keys: Up/Down, Home/End, Enter, Left/Right (the next
//! menu), Escape. Choosing an item closes the menu and sends the item's
//! `on-click` action (event "click", node: the `menu-item`), so the app
//! handles it like a button. A `menu-item` with `checked` shows a check
//! mark; `disabled` items cannot be chosen.
//!
//! A context menu opens where the app says, usually on a right-click: put
//! an `on-press` handler on the area and call
//! [`Widgets::open_context_menu`] when `action.button == PointerButton::Secondary`.

use super::list::ListSpec;
use super::{Anchor, Names, Widgets, parts};
use crate::tree::{children, copy_props, is, parent, screen_rect};
use renderfi::{Error, NodeId, Ui, atoms};

pub(crate) fn sync(ui: &mut Ui, n: &Names, menu: NodeId) -> Result<(), Error> {
    if !parts::built(ui, menu, n.menu_title) {
        parts::add(ui, menu, 0, "menu-title", "")?;
    }
    let title = parts::part(ui, menu, 0)?;
    copy_props(ui, menu, title, &[(n.title, atoms::TEXT), (n.title_key, atoms::TEXT_KEY)])
}

impl Widgets {
    /// Open the items of a menu of a menu-bar under it.
    pub(crate) fn open_menu(&mut self, ui: &mut Ui, menu: NodeId) -> Result<(), Error> {
        let r = screen_rect(ui, menu).ok_or(Error::InvalidHandle { node: menu })?;
        self.open_menu_at(ui, menu, Anchor::Below(r))
    }

    /// Open the items of a menu or context-menu.
    pub(crate) fn open_menu_at(&mut self, ui: &mut Ui, menu: NodeId, anchor: Anchor) -> Result<(), Error> {
        // (no tooltip next to a menu: a long press may have shown one)
        self.tooltip_block(ui);
        let sources: Vec<NodeId> = children(ui, menu).iter().copied().filter(|&c| is(ui, c, self.n.menu_item) || is(ui, c, self.n.menu_separator)).collect();
        self.open_list(ui, menu, anchor, ListSpec { sources: &sources, class: "menu-popup", role: "menu", item_role: "menuitem", current: None, keep_focus: false })?;
        let p = self.popup.as_ref().map(|p| p.node).ok_or(Error::NO_NODE)?;
        // the menu is named like its title (a context-menu has none)
        copy_props(ui, menu, p, &[(self.n.title, atoms::LABEL), (self.n.title_key, atoms::LABEL_KEY)])?;
        if let Anchor::Below(_) = anchor {
            // a menu list need not be as wide as its title
            ui.set(p, atoms::MIN_WIDTH, renderfi::Value::Null)?;
        }
        Ok(())
    }

    /// The pointer entered `menu` (its on-hover). While another menu of
    /// the same bar is open, this one opens instead.
    pub(crate) fn menu_hover(&mut self, ui: &mut Ui, menu: NodeId) -> Result<(), Error> {
        match &self.popup {
            Some(p) if p.owner != menu && is(ui, p.owner, self.n.menu) && parent(ui, p.owner) == parent(ui, menu) => self.open_menu(ui, menu),
            _ => Ok(()),
        }
    }
}
