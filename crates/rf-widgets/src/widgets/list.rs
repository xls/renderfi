//! Popup lists: the list of a select or combo-box, and the items of a menu
//! or context-menu. They show rows made from source nodes (`option` or
//! `menu-item`); choosing a row sets the select's or combo-box's value, or
//! sends the menu-item's `on-click` action.

use super::{Anchor, Popup, PopupBody, Widgets, parts};
use crate::tree::{children, copy_props, is, parent};
use renderfi::{Atom, Error, Key, NodeId, Ui, Value, atoms};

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
    pub(crate) fn choose(&mut self, ui: &mut Ui, i: usize) -> Result<(), Error> {
        let Some(Popup { owner, body: PopupBody::List(list), .. }) = &self.popup else { return Ok(()) };
        let (owner, (row, src)) = (*owner, list.rows[i]);
        if ui.get(row, atoms::DISABLED) == Ok(Value::Bool(true)) {
            return Ok(());
        }
        self.close_popup(ui);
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

    /// Keys for the open popup. Escape is left to the core (it sends the
    /// popup's on-dismiss).
    pub(crate) fn popup_key(&mut self, ui: &mut Ui, key: &Key, mods: renderfi::Modifiers) -> bool {
        if matches!(self.popup, Some(Popup { body: PopupBody::Calendar(_), .. })) {
            return self.calendar_key(ui, key, mods);
        }
        let Some(p) = &mut self.popup else { return false };
        let owner = p.owner;
        let list = match &mut p.body {
            PopupBody::List(list) => list,
            PopupBody::Custom => return self.composite_key(ui, owner, key, mods),
            PopupBody::Color(_) | PopupBody::Calendar(_) => return false,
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
