//! Popup lists: the list of a select, and the items of a menu or
//! context-menu. Both show rows made from source nodes (`option` or
//! `menu-item`); choosing a row either sets the select's value or sends
//! the menu-item's `on-click` action.

use super::{Anchor, Popup, PopupBody, Widgets, parts};
use crate::tree::{children, copy_props, is, parent};
use renderfi::{Error, Key, NodeId, Ui, Value, atoms};

/// An open popup list.
pub(crate) struct List {
    /// One row per choosable source: (row node, option or menu-item).
    pub rows: Vec<(NodeId, NodeId)>,
    /// The row chosen with the arrow keys.
    pub highlight: Option<usize>,
}

/// How to build a popup list ([`Widgets::open_list`]).
pub struct ListSpec<'a> {
    /// The nodes the rows are made from: `option`s, `menu-item`s and
    /// `menu-separator`s. A row shows the text of its source node.
    pub sources: &'a [NodeId],
    /// Class of the popup node, for CSS.
    pub class: &'a str,
    /// Accessibility roles of the popup ("listbox", "menu") and of its rows.
    pub role: &'a str,
    pub item_role: &'a str,
    /// Index into `sources` of the row to mark and highlight (a select's value).
    pub current: Option<usize>,
}

impl Widgets {
    /// Open a popup list for `owner` (a select, a menu, or a composite
    /// widget). When the user chooses a row, a select gets the value, a
    /// composite widget gets [`super::Composite::picked`] with the row's
    /// source node, and any other owner makes the source's `on-click` action.
    pub fn open_list(&mut self, ui: &mut Ui, owner: NodeId, anchor: Anchor, spec: ListSpec) -> Result<(), Error> {
        let popup = self.new_popup(ui, owner, spec.class, spec.role, anchor)?;
        if let Anchor::Below(r) = anchor {
            // a list is at least as wide as what opened it
            ui.set(popup, atoms::MIN_WIDTH, r.width)?;
        }
        // a check column only when something can be checked
        let checks = spec.current.is_some() || spec.sources.iter().any(|&s| ui.context().get_set(s, atoms::CHECKED).is_some());
        let mut rows = Vec::with_capacity(spec.sources.len());
        for (i, &src) in spec.sources.iter().enumerate() {
            if is(ui, src, self.n.menu_separator) {
                ui.add(Some(popup), "popup-separator", "")?;
                continue;
            }
            let row = ui.add(Some(popup), "popup-item", "")?;
            ui.set(row, atoms::ROLE, spec.item_role)?;
            let on = spec.current == Some(i) || ui.get(src, atoms::CHECKED) == Ok(Value::Bool(true));
            if on {
                ui.set(row, atoms::CHECKED, true)?;
            }
            if ui.get(src, atoms::DISABLED) == Ok(Value::Bool(true)) {
                ui.set(row, atoms::DISABLED, true)?;
            }
            if checks {
                let mark = parts::icon(ui, row, 0, "rf-check", "popup-check")?;
                ui.set(mark, atoms::OPACITY, if on { 1.0 } else { 0.0 })?;
            }
            let text = ui.add(Some(row), "popup-text", "")?;
            copy_props(ui, src, text, &[(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY), (atoms::TEXT_ARGS, atoms::TEXT_ARGS)])?;
            if let Some(Value::String(s)) = ui.context().get_set(src, self.n.shortcut).cloned() {
                ui.add(Some(row), "box", "flex-grow: 1")?;
                let key = ui.add(Some(row), "popup-text", "")?;
                ui.set(key, atoms::TEXT, Value::String(s))?;
                ui.set(key, atoms::CLASS, "popup-shortcut")?;
            }
            rows.push((row, src));
        }
        let highlight = spec.current.and_then(|c| rows.iter().position(|&(_, s)| s == spec.sources[c]));
        let mut list = List { rows, highlight: None };
        list.set_highlight(ui, highlight)?;
        self.show_popup(ui, popup, owner, anchor, PopupBody::List(list));
        Ok(())
    }

    /// A row of the open list was clicked.
    pub(crate) fn choose_row(&mut self, ui: &mut Ui, row: NodeId) -> Result<(), Error> {
        let Some(Popup { body: PopupBody::List(list), .. }) = &self.popup else { return Ok(()) };
        match list.rows.iter().position(|&(r, _)| r == row) {
            Some(i) => self.choose(ui, i),
            None => Ok(()),
        }
    }

    /// Choose row `i` of the open list: close it, then set the select's
    /// value or send the menu-item's action.
    fn choose(&mut self, ui: &mut Ui, i: usize) -> Result<(), Error> {
        let Some(Popup { owner, body: PopupBody::List(list), .. }) = &self.popup else { return Ok(()) };
        let (owner, (row, src)) = (*owner, list.rows[i]);
        if ui.get(row, atoms::DISABLED) == Ok(Value::Bool(true)) {
            return Ok(());
        }
        self.close_popup(ui);
        if is(ui, owner, self.n.select) {
            let value = super::select::option_value(ui, src);
            self.set_select(ui, owner, &value)
        } else if let Some(super::WidgetKind::Custom(i)) = crate::tree::type_of(ui, owner).and_then(|ty| self.custom.kind(ty)) {
            self.composite_call(ui, i, owner, |w, cx| w.picked(cx, src)).unwrap_or(Ok(()))
        } else {
            self.emit(ui, src, atoms::ON_CLICK, "click");
            Ok(())
        }
    }

    /// Keys for the open popup. Escape is left to the core (it sends the
    /// popup's on-dismiss).
    pub(crate) fn popup_key(&mut self, ui: &mut Ui, key: &Key, mods: renderfi::Modifiers) -> bool {
        let Some(p) = &mut self.popup else { return false };
        let owner = p.owner;
        let list = match &mut p.body {
            PopupBody::List(list) => list,
            PopupBody::Custom => return self.composite_key(ui, owner, key, mods),
            PopupBody::Color(_) => return false,
        };
        let n = list.rows.len();
        // the next row in a direction that is not disabled
        let step = |from: Option<usize>, back: bool| -> Option<usize> {
            let mut i = from;
            for _ in 0..n {
                let next = match (i, back) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), false) => (i + 1) % n,
                    (Some(i), true) => (i + n - 1) % n,
                };
                if ui.get(list.rows[next].0, atoms::DISABLED) != Ok(Value::Bool(true)) {
                    return Some(next);
                }
                i = Some(next);
            }
            None
        };
        let r = match key {
            Key::Down | Key::Up if n > 0 => {
                let to = step(list.highlight, *key == Key::Up);
                list.set_highlight(ui, to)
            }
            Key::Home if n > 0 => {
                let to = step(None, false);
                list.set_highlight(ui, to)
            }
            Key::End if n > 0 => {
                let to = step(None, true);
                list.set_highlight(ui, to)
            }
            Key::Enter | Key::Char(' ') => match list.highlight {
                Some(i) => self.choose(ui, i),
                None => Ok(()),
            },
            Key::Left | Key::Right if is(ui, owner, self.n.menu) => {
                // the menu before or after this one in its bar
                let Some(bar) = parent(ui, owner) else { return false };
                let menus: Vec<NodeId> = children(ui, bar).iter().copied().filter(|&m| is(ui, m, self.n.menu)).collect();
                let i = menus.iter().position(|&m| m == owner).unwrap_or(0);
                let next = if *key == Key::Right { (i + 1) % menus.len() } else { (i + menus.len() - 1) % menus.len() };
                self.open_menu(ui, menus[next])
            }
            _ => return false,
        };
        debug_assert!(r.is_ok(), "popup key: {r:?}");
        true
    }
}

impl List {
    /// Mark row `to` with the class `highlight` (keyboard choice).
    fn set_highlight(&mut self, ui: &mut Ui, to: Option<usize>) -> Result<(), Error> {
        if let Some(old) = self.highlight {
            ui.remove_class(self.rows[old].0, "highlight")?;
        }
        if let Some(new) = to {
            ui.add_class(self.rows[new].0, "highlight")?;
        }
        self.highlight = to;
        Ok(())
    }
}
