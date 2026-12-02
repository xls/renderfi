//! Popup lists: the list of a select or combo-box, and the items of a menu
//! or context-menu. They show rows made from source nodes (`option` or
//! `menu-item`); choosing a row sets the select's or combo-box's value, or
//! sends the menu-item's `on-click` action.

use super::{Anchor, Popup, PopupBody, Widgets, parts};
use crate::tree::{children, copy_props, is, parent};
use renderfi::{Atom, Error, Key, NodeId, TypeId, Ui, Value, atoms};

/// An open popup list.
pub(crate) struct List {
    /// One row per choosable source: (row node, option or menu-item).
    pub rows: Vec<(NodeId, NodeId)>,
    /// The row chosen with the arrow keys.
    pub highlight: Option<usize>,
    /// The node that keeps the focus while the list is open (a combo-box's
    /// input): its `active-descendant` names the highlighted row.
    pub active: Option<NodeId>,
    /// What the rows were made from, to make them again when a source
    /// changes while the list is open: the sources, the rows' role, the
    /// marked source, and a number for what the sources showed.
    sources: Vec<NodeId>,
    item_role: String,
    current: Option<usize>,
    seen: u64,
}

/// An open submenu: a popup node inside the popup of the menu (or of the
/// submenu) that holds its parent row.
pub(crate) struct Sub {
    pub node: NodeId,
    pub list: List,
    /// The row of the menu that opened it.
    pub row: NodeId,
    pub anchor: Anchor,
    pub placed: bool,
}

/// The `menu-item`s and separators inside a menu-item: its submenu. Empty
/// for an item that is a plain choice.
fn submenu_kids(ui: &Ui, item: TypeId, sep: TypeId, src: NodeId) -> Vec<NodeId> {
    children(ui, src).iter().copied().filter(|&c| is(ui, c, item) || is(ui, c, sep)).collect()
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
    /// Leave the focus where it is (a combo-box keeps typing) instead of
    /// giving it to the list.
    pub keep_focus: bool,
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
        let mut list = List { rows: Vec::new(), highlight: None, active: spec.keep_focus.then(|| ui.focused().or(ui.editing())).flatten(), sources: Vec::new(), item_role: String::new(), current: None, seen: 0 };
        self.fill_list(ui, popup, &mut list, &spec)?;
        if spec.keep_focus {
            let back = list.active;
            self.popup = Some(Popup { node: popup, owner, back, anchor, placed: false, body: PopupBody::List(list) });
        } else {
            self.show_popup(ui, popup, owner, anchor, PopupBody::List(list));
        }
        Ok(())
    }

    /// Build the rows of `popup` from the sources (the old rows go).
    pub(crate) fn fill_list(&mut self, ui: &mut Ui, popup: NodeId, list: &mut List, spec: &ListSpec) -> Result<(), Error> {
        list.set_highlight(ui, None)?;
        for c in children(ui, popup).to_vec() {
            ui.destroy(c)?;
        }
        // a check column only when something can be checked
        let checks = spec.current.is_some() || spec.sources.iter().any(|&s| ui.context().get_set(s, atoms::CHECKED).is_some());
        list.rows.clear();
        for (i, &src) in spec.sources.iter().enumerate() {
            if is(ui, src, self.n.menu_separator) {
                ui.add(Some(popup), "popup-separator", "")?;
                continue;
            }
            let row = ui.add(Some(popup), "popup-item", "")?;
            ui.set(row, atoms::ROLE, spec.item_role)?;
            if list.active.is_some() {
                // named, so the focused input can point at it
                ui.set(row, atoms::ID, format!("rf-popup-row-{}", list.rows.len()))?;
            }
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
            // an icon of the source (a toolbar button) shows in the row too
            if let Some(src_icon) = find_type(ui, src, self.n.pack.svg) {
                let name = ui.context().get_set(src_icon, atoms::SRC).cloned().unwrap_or(Value::Null);
                let at = children(ui, row).len();
                let icon = parts::add(ui, row, at, "svg", "popup-icon")?;
                ui.set(icon, atoms::SRC, name)?;
            }
            let text = ui.add(Some(row), "popup-text", "")?;
            let (from, pairs) = self.row_text(ui, src);
            copy_props(ui, from, text, &pairs)?;
            if let Some(Value::String(s)) = ui.context().get_set(src, self.n.shortcut).cloned() {
                ui.add(Some(row), "box", "flex-grow: 1")?;
                let key = ui.add(Some(row), "popup-text", "")?;
                ui.set(key, atoms::TEXT, super::shortcut::shown(&s))?;
                ui.set(key, atoms::CLASS, "popup-shortcut")?;
            }
            if !submenu_kids(ui, self.n.menu_item, self.n.menu_separator, src).is_empty() {
                // a submenu: an arrow at the end of the row
                ui.add_class(row, "submenu")?;
                ui.add(Some(row), "box", "flex-grow: 1")?;
                let at = children(ui, row).len();
                parts::icon(ui, row, at, "rf-right", "popup-arrow")?;
            }
            list.rows.push((row, src));
        }
        (list.sources, list.item_role, list.current) = (spec.sources.to_vec(), spec.item_role.to_string(), spec.current);
        list.seen = self.sources_shown(ui, spec.sources);
        let highlight = spec.current.and_then(|c| list.rows.iter().position(|&(_, s)| s == spec.sources[c]));
        list.set_highlight(ui, highlight)
    }

    /// A number for what the rows of `sources` show: their texts, keys,
    /// shortcuts, marks and icons. It changes when one of them changes.
    fn sources_shown(&self, ui: &Ui, sources: &[NodeId]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let ctx = ui.context();
        for &src in sources {
            let (from, pairs) = self.row_text(ui, src);
            let icon = find_type(ui, src, self.n.pack.svg).and_then(|i| ctx.get_set(i, atoms::SRC));
            let shown = [ctx.get_set(src, atoms::CHECKED), ctx.get_set(src, atoms::DISABLED), ctx.get_set(src, self.n.shortcut), icon];
            for v in pairs.iter().map(|(a, _)| ctx.get_set(from, *a)).chain(shown) {
                format!("{v:?}").hash(&mut h);
            }
        }
        h.finish()
    }

    /// The open list follows its sources: when a text, a shortcut or a
    /// mark of an `option` or `menu-item` changed while the list is open
    /// (a data binding, `ui.set`, the inspector), the rows are made again.
    /// One place for every list: menus, selects, combo boxes, toolbars.
    pub(crate) fn follow_sources(&mut self, ui: &mut Ui) {
        let Some(Popup { body: PopupBody::List(list), .. }) = &self.popup else { return };
        let sources: Vec<NodeId> = list.sources.iter().copied().filter(|s| ui.context().node(*s).is_some()).collect();
        if sources.len() == list.sources.len() && self.sources_shown(ui, &sources) == list.seen {
            return;
        }
        // (the marked source and the highlighted row stay, when they are still there)
        let current = list.current.and_then(|c| sources.iter().position(|s| *s == list.sources[c]));
        let highlighted = list.highlight.and_then(|h| list.rows.get(h)).map(|r| r.1);
        let item_role = list.item_role.clone();
        let Some(mut popup) = self.popup.take() else { return };
        self.subs.clear();
        if let PopupBody::List(list) = &mut popup.body {
            let spec = ListSpec { sources: &sources, class: "", role: "", item_role: &item_role, current, keep_focus: false };
            let done = self.fill_list(ui, popup.node, list, &spec);
            debug_assert!(done.is_ok(), "an open list follows its sources: {done:?}");
            let again = highlighted.and_then(|src| list.rows.iter().position(|r| r.1 == src));
            if again.is_some() {
                let _ = list.set_highlight(ui, again);
            }
        }
        self.popup = Some(popup);
    }

    /// A row of the open list or of an open submenu was clicked.
    pub(crate) fn choose_row(&mut self, ui: &mut Ui, row: NodeId) -> Result<(), Error> {
        match self.find_row(row) {
            Some((level, i)) => self.choose_at(ui, level, i),
            None => Ok(()),
        }
    }

    /// Where a row of the open menu is: the level (0 is the menu, 1 and up
    /// are its submenus) and the index in that level's list.
    fn find_row(&self, row: NodeId) -> Option<(usize, usize)> {
        let Some(Popup { body: PopupBody::List(root), .. }) = &self.popup else { return None };
        let at = |list: &List| list.rows.iter().position(|&(r, _)| r == row);
        at(root).map(|i| (0, i)).or_else(|| self.subs.iter().enumerate().find_map(|(k, s)| at(&s.list).map(|i| (k + 1, i))))
    }

    fn list_at(&mut self, level: usize) -> Option<&mut List> {
        match level {
            0 => match &mut self.popup {
                Some(Popup { body: PopupBody::List(list), .. }) => Some(list),
                _ => None,
            },
            k => self.subs.get_mut(k - 1).map(|s| &mut s.list),
        }
    }

    /// Choose row `i` of the list at `level`. A row with a submenu opens it
    /// and keeps the menu open.
    fn choose_at(&mut self, ui: &mut Ui, level: usize, i: usize) -> Result<(), Error> {
        let Some(Popup { owner, .. }) = &self.popup else { return Ok(()) };
        let owner = *owner;
        let Some(&(row, src)) = self.list_at(level).and_then(|l| l.rows.get(i)) else { return Ok(()) };
        if ui.get(row, atoms::DISABLED) == Ok(Value::Bool(true)) {
            return Ok(());
        }
        if !submenu_kids(ui, self.n.menu_item, self.n.menu_separator, src).is_empty() {
            return self.open_sub(ui, level, i, true);
        }
        self.close_popup(ui);
        #[cfg(feature = "autofill")]
        if self.autofill_owns(owner) {
            return self.autofill_pick(ui, owner, i);
        }
        if is(ui, owner, self.n.select) {
            let value = super::select::option_value(ui, src);
            self.set_select(ui, owner, &value)
        } else if is(ui, owner, self.n.combo.combo) {
            self.combo_choose(ui, owner, src)
        } else if let Some(super::WidgetKind::Custom(i)) = crate::tree::type_of(ui, owner).and_then(|ty| self.custom.kind(ty)) {
            self.composite_call(ui, i, owner, |w, cx| w.picked(cx, src)).unwrap_or(Ok(()))
        } else if let Some(r) = self.pack_choose(ui, owner, src) {
            r
        } else if self.is_edit_menu(owner) {
            self.edit_menu_choose(ui, src)
        } else {
            self.emit(ui, src, atoms::ON_CLICK, "click");
            Ok(())
        }
    }

    /// Open the submenu of row `i` of the list at `level` (the submenus
    /// of deeper levels close). With `first`, the first item is highlighted.
    fn open_sub(&mut self, ui: &mut Ui, level: usize, i: usize, first: bool) -> Result<(), Error> {
        let Some(root) = self.popup.as_ref().map(|p| p.node) else { return Ok(()) };
        let Some(&(row, src)) = self.list_at(level).and_then(|l| l.rows.get(i)) else { return Ok(()) };
        let kids = submenu_kids(ui, self.n.menu_item, self.n.menu_separator, src);
        if kids.is_empty() || ui.get(row, atoms::DISABLED) == Ok(Value::Bool(true)) {
            return Ok(());
        }
        let open = self.subs.get(level).is_some_and(|s| s.row == row);
        if !open {
            self.close_subs_from(ui, level);
            let holder = if level == 0 { root } else { self.subs[level - 1].node };
            let node = ui.add(Some(holder), "popup", "")?;
            ui.set(node, atoms::CLASS, "menu-popup submenu-popup")?;
            ui.set(node, atoms::ROLE, "menu")?;
            let rect = crate::tree::screen_rect(ui, row).ok_or(Error::InvalidHandle { node: row })?;
            crate::tree::place_at(ui, node, rect.x + rect.width, rect.y)?;
            let mut list = List { rows: Vec::new(), highlight: None, active: None, sources: Vec::new(), item_role: String::new(), current: None, seen: 0 };
            let spec = ListSpec { sources: &kids, class: "", role: "menu", item_role: "menuitem", current: None, keep_focus: false };
            self.fill_list(ui, node, &mut list, &spec)?;
            self.subs.push(Sub { node, list, row, anchor: Anchor::Submenu(rect), placed: false });
        }
        // the row that opened it stays lit
        if let Some(list) = self.list_at(level) {
            list.set_highlight(ui, Some(i))?;
        }
        if first && let Some(sub) = self.subs.get_mut(level) {
            let n = sub.list.rows.len();
            let at = (0..n).find(|&k| ui.get(sub.list.rows[k].0, atoms::DISABLED) != Ok(Value::Bool(true)));
            sub.list.set_highlight(ui, at)?;
        }
        Ok(())
    }

    /// Close the submenu at index `from` and the ones inside it.
    pub(crate) fn close_subs_from(&mut self, ui: &mut Ui, from: usize) {
        if let Some(node) = self.subs.get(from).map(|s| s.node) {
            self.subs.truncate(from);
            // (the deeper submenus are inside its node)
            let _ = ui.destroy(node);
        }
    }

    /// The pointer came over a row of the open menu. The highlight moves to
    /// it, so one row is lit at a time (as in macOS, Windows and browsers:
    /// the chosen row keeps only its check mark), and the arrow keys go on
    /// from there. A row with a submenu opens it; any other row closes the
    /// submenus after its level.
    pub(crate) fn item_hover(&mut self, ui: &mut Ui, row: NodeId) -> Result<(), Error> {
        let Some((level, i)) = self.find_row(row) else { return Ok(()) };
        if ui.get(row, atoms::DISABLED) == Ok(Value::Bool(true)) {
            return Ok(());
        }
        let src = self.list_at(level).map(|l| l.rows[i].1).ok_or(Error::NO_NODE)?;
        let has_sub = !submenu_kids(ui, self.n.menu_item, self.n.menu_separator, src).is_empty();
        if let Some(list) = self.list_at(level)
            && list.highlight != Some(i)
        {
            list.set_highlight(ui, Some(i))?;
        }
        if !has_sub && self.subs.is_empty() {
            return Ok(());
        }
        if has_sub {
            self.open_sub(ui, level, i, false)
        } else {
            self.close_subs_from(ui, level);
            Ok(())
        }
    }

    /// Keys for the open popup. Escape is left to the core (it sends the
    /// popup's on-dismiss).
    pub(crate) fn popup_key(&mut self, ui: &mut Ui, key: &Key, mods: renderfi::Modifiers) -> bool {
        if matches!(self.popup, Some(Popup { body: PopupBody::Calendar(_), .. })) {
            return self.calendar_key(ui, key, mods);
        }
        let Some(p) = &mut self.popup else { return false };
        let owner = p.owner;
        // keys go to the innermost open submenu
        let level = self.subs.len();
        let rtl = crate::tree::is_rtl(ui, p.node);
        let (item, sep) = (self.n.menu_item, self.n.menu_separator);
        let list = match (self.subs.last_mut(), &mut p.body) {
            (Some(sub), _) => &mut sub.list,
            (None, PopupBody::List(list)) => list,
            (None, PopupBody::Custom) => return self.composite_key(ui, owner, key, mods),
            (None, PopupBody::Color(_) | PopupBody::Calendar(_)) => return false,
        };
        // the key that opens a submenu points the way the submenu opens
        let forward = if rtl { Key::Left } else { Key::Right };
        let sub_row = list.highlight.filter(|&h| !submenu_kids(ui, item, sep, list.rows[h].1).is_empty());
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
                Some(i) => self.choose_at(ui, level, i),
                None => Ok(()),
            },
            Key::Left | Key::Right if *key == forward && sub_row.is_some() => self.open_sub(ui, level, sub_row.unwrap_or(0), true),
            // the other way closes the innermost submenu
            Key::Left | Key::Right if *key != forward && level > 0 => {
                self.close_subs_from(ui, level - 1);
                Ok(())
            }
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

impl Widgets {
    /// Where the text of a row comes from: the source's text, else its
    /// label, else its tooltip, else the first text inside it (a toolbar
    /// button in an overflow menu).
    fn row_text(&self, ui: &Ui, src: NodeId) -> (NodeId, [(Atom, Atom); 3]) {
        let set = |a: Atom| matches!(ui.context().get_set(src, a), Some(Value::String(s)) if !s.is_empty());
        let args = (atoms::TEXT_ARGS, atoms::TEXT_ARGS);
        let text = [(atoms::TEXT, atoms::TEXT), (atoms::TEXT_KEY, atoms::TEXT_KEY), args];
        if set(atoms::TEXT) || set(atoms::TEXT_KEY) {
            (src, text)
        } else if set(atoms::LABEL) || set(atoms::LABEL_KEY) {
            (src, [(atoms::LABEL, atoms::TEXT), (atoms::LABEL_KEY, atoms::TEXT_KEY), args])
        } else if set(self.n.tooltip) || set(self.n.tooltip_key) {
            (src, [(self.n.tooltip, atoms::TEXT), (self.n.tooltip_key, atoms::TEXT_KEY), args])
        } else {
            (find_type(ui, src, self.n.pack.text).unwrap_or(src), text)
        }
    }
}

/// The first node of type `ty` inside `root` (not `root` itself), in tree order.
fn find_type(ui: &Ui, root: NodeId, ty: renderfi::TypeId) -> Option<NodeId> {
    let mut stack: Vec<NodeId> = children(ui, root).iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        if is(ui, n, ty) {
            return Some(n);
        }
        stack.extend(children(ui, n).iter().rev());
    }
    None
}

impl List {
    /// Mark row `to` with the class `highlight` (keyboard choice).
    /// A list whose rows were made elsewhere (the suggestions of
    /// autofill): there are no sources to follow.
    #[cfg(feature = "autofill")]
    pub(crate) fn plain(rows: Vec<(NodeId, NodeId)>, active: Option<NodeId>) -> List {
        use std::hash::Hasher;
        // (what `sources_shown` gives for no sources)
        let seen = std::collections::hash_map::DefaultHasher::new().finish();
        List { rows, highlight: None, active, sources: Vec::new(), item_role: String::new(), current: None, seen }
    }

    pub(crate) fn set_highlight(&mut self, ui: &mut Ui, to: Option<usize>) -> Result<(), Error> {
        if let Some(old) = self.highlight.filter(|&i| i < self.rows.len()) {
            ui.remove_class(self.rows[old].0, "highlight")?;
        }
        if let Some(new) = to {
            ui.add_class(self.rows[new].0, "highlight")?;
        }
        if let Some(a) = self.active {
            // the focus stays in the input: it points at the row instead
            let id = to.map_or(Value::Null, |i| Value::from(format!("rf-popup-row-{i}")));
            ui.set(a, atoms::ACTIVE_DESCENDANT, id)?;
        }
        self.highlight = to;
        Ok(())
    }

    /// The source (option) of the highlighted row.
    pub(crate) fn highlighted(&self) -> Option<NodeId> {
        self.highlight.and_then(|i| self.rows.get(i)).map(|r| r.1)
    }
}
