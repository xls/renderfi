//! `toolbar`: a row (or column) of buttons and other widgets.
//!
//! ```text
//! <toolbar label="Tools" orientation="vertical" on-change="tool">
//!   <button group="tool" checked on-click="tool.move" tooltip="Move"><svg src="move"/></button>
//!   <button group="tool" on-click="tool.rotate" tooltip="Rotate"><svg src="rotate"/></button>
//!   <toolbar-separator/>
//!   <toggle on-change="snap">Snap</toggle>
//! </toolbar>
//! ```
//!
//! **Keys.** Tab stops at one item of the toolbar only (roving focus):
//! the last one used, at first the checked button or the first item. The
//! arrow keys move between the items (Left/Right in a row, Up/Down in a
//! column), Home and End go to the ends, Enter or Space press a button.
//! A widget in the toolbar keeps the keys it uses (a select keeps
//! Up/Down; Left/Right still move on).
//!
//! **Groups.** Buttons with the same `group` are exclusive: a click checks
//! one (`checked`, so CSS can use `:checked`) and unchecks the others, and
//! the toolbar sends its `on-change` action (node: the toolbar, target:
//! the button). [`checked`] tells which button of a group is checked. The
//! buttons' own `on-click` actions are sent as usual.
//!
//! **Overflow.** Items that do not fit are hidden, from the end, and a
//! `toolbar-overflow` button (») shows at the end. It opens a menu of the
//! hidden items (the popup list of menus). A separator hides with the item
//! after it.
//!
//! Vertical toolbars show the tooltips of their items at the side.
//!
//! Parts: `toolbar-overflow` with an svg. The toolbar has the class
//! `vertical` when `orientation="vertical"`.

use super::pack::{action, child_holding};
use super::shared::{arrow_step, class_if, rove, rove_to, shown, step_to, tab_stop};
use super::{ACTION_PREFIX, Anchor, Names, Widgets, action as core_action, list::ListSpec, parts};
use crate::tree::{add_type, children, flag, inside, is, parent, prop, put, screen_rect, string};
use renderfi::{Action, Context, Error, Key, Kind, NodeId, Rect, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "toolbar", "box", "A row or column of buttons and widgets with one Tab stop, arrow keys, exclusive groups and an overflow menu.",
        &[("role", "toolbar"), ("on-click", action::TOOLBAR), ("on-key", core_action::KEY), ("focusable", "false"),
          ("flex-direction", "row"), ("align-items", "center"), ("overflow", "hidden"), ("min-width", "0"), ("min-height", "0")],
        vec![s("orientation", "'horizontal' (a row, the default) or 'vertical' (a column)."), s("on-change", "Action name sent when a button of a group gets checked (target: the button).")])?;
    add_type(ctx, "toolbar-separator", "box", "A line between groups of toolbar items.", &[("role", "separator"), ("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "toolbar-overflow", "box", "The » button of a toolbar: it lists the items that do not fit. Made by the widget.",
        &[("role", "button"), ("label", "More"), ("label-key", "rf.more"), ("on-click", action::TOOLBAR_MORE), ("cursor", "pointer"), ("display", "none"), ("flex-shrink", "0"),
          ("justify-content", "center"), ("align-items", "center")], vec![])?;
    Ok(())
}

/// The checked button of `group` in a toolbar.
pub fn checked(ui: &Ui, toolbar: NodeId, group: &str) -> Option<NodeId> {
    let g = ui.context().intern("group");
    children(ui, toolbar).iter().copied().find(|&c| string(ui, c, g) == group && flag(ui, c, atoms::CHECKED))
}

/// Check `button` and uncheck the other buttons of its group. Sends no action.
pub fn set_checked(ui: &mut Ui, button: NodeId) -> Result<(), Error> {
    let g = ui.context().intern("group");
    let group = string(ui, button, g);
    let Some(bar) = parent(ui, button) else { return Err(Error::NO_NODE) };
    for c in children(ui, bar).to_vec() {
        if c == button || (!group.is_empty() && string(ui, c, g) == group) {
            ui.set(c, atoms::CHECKED, c == button)?;
        }
    }
    Ok(())
}

fn vertical(ui: &Ui, n: &Names, bar: NodeId) -> bool {
    string(ui, bar, n.pack.orientation) == "vertical"
}

/// Can the focus go to this child of a toolbar (a button, a widget, a field)?
fn interactive(ui: &Ui, n: &Names, node: NodeId) -> bool {
    let has = |p| matches!(ui.get(node, p), Ok(Value::String(s)) if !s.is_empty());
    let is_a = |ty| ui.context().node(node).is_some_and(|x| ui.context().registry().is_a(x.ty, ty));
    is_a(n.pack.button) || is_a(n.pack.input) || has(atoms::ON_CLICK) || has(atoms::ON_KEY)
}

/// Can this item work from a row of the overflow menu (a button, a
/// checkbox or a toggle; not a select or a slider)?
fn in_menu(ui: &Ui, n: &Names, item: NodeId) -> bool {
    let widget = crate::tree::type_of(ui, item).and_then(|t| n.kind(t));
    interactive(ui, n, item) && (widget.is_none() || is(ui, item, n.checkbox) || is(ui, item, n.toggle))
}

/// The items the arrow keys go through: interactive children that show.
fn items(ui: &Ui, n: &Names, bar: NodeId) -> Vec<NodeId> {
    children(ui, bar).iter().copied().filter(|&c| shown(ui, c) && interactive(ui, n, c)).collect()
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, bar: NodeId) -> Result<(), Error> {
    // the overflow button is the last child (children added later go before it)
    let kids = children(ui, bar);
    let last = kids.len().saturating_sub(1);
    match kids.iter().position(|&c| is(ui, c, n.pack.toolbar_more)) {
        Some(i) if i == last => {}
        Some(i) => {
            let more = kids[i];
            put(ui, bar, last, more)?;
        }
        None => {
            let more = parts::add(ui, bar, kids.len(), "toolbar-overflow", "")?;
            parts::icon(ui, more, 0, "rf-more", "")?;
        }
    }
    let v = vertical(ui, n, bar);
    class_if(ui, bar, "vertical", v)?;
    let dir = if v { Value::Atom(atoms::COLUMN) } else { Value::Null };
    if ui.context().get_set(bar, atoms::FLEX_DIRECTION).cloned().unwrap_or(Value::Null) != dir {
        ui.set(bar, atoms::FLEX_DIRECTION, dir)?;
    }
    let items = items(ui, n, bar);
    let stop = tab_stop(ui, &items).or_else(|| items.iter().copied().find(|&i| flag(ui, i, atoms::CHECKED)));
    rove(ui, &items, stop)
}

/// Where a tooltip of `owner` goes: at its side in a vertical toolbar.
pub(crate) fn tip_side(ui: &Ui, n: &Names, owner: NodeId) -> Option<Rect> {
    let bar = parent(ui, owner).filter(|&p| is(ui, p, n.pack.toolbar))?;
    vertical(ui, n, bar).then(|| screen_rect(ui, owner)).flatten()
}

impl Widgets {
    /// The toolbar and its item that hold `node`.
    fn toolbar_item(&self, ui: &Ui, node: NodeId) -> Option<(NodeId, NodeId)> {
        let mut at = node;
        while let Some(p) = parent(ui, at) {
            if is(ui, p, self.n.pack.toolbar) {
                return Some((p, at));
            }
            at = p;
        }
        None
    }

    /// Press a button of a toolbar: send its `on-click` (when `click`),
    /// and check it if it is in a group.
    fn toolbar_press(&mut self, ui: &mut Ui, bar: NodeId, item: NodeId, click: bool) -> Result<(), Error> {
        if click {
            self.emit(ui, item, atoms::ON_CLICK, "click");
        }
        if string(ui, item, self.n.pack.group).is_empty() || flag(ui, item, atoms::CHECKED) {
            return Ok(());
        }
        set_checked(ui, item)?;
        if let Some(mut a) = super::action_for(ui, bar, atoms::ON_CHANGE, "change") {
            a.target = item;
            self.out.push(a);
        }
        Ok(())
    }

    /// A click in a toolbar that no item took (a button without `on-click`).
    pub(crate) fn toolbar_click(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        match child_holding(ui, a.node, a.target) {
            Some(item) if interactive(ui, &self.n, item) || !string(ui, item, self.n.pack.group).is_empty() => self.toolbar_press(ui, a.node, item, false),
            _ => Ok(()),
        }
    }

    /// Any click inside a toolbar: the item becomes the Tab stop and gets
    /// the focus; a button of a group with its own `on-click` gets checked.
    pub(crate) fn toolbar_seen(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some((bar, item)) = self.toolbar_item(ui, a.target) else { return Ok(()) };
        if !interactive(ui, &self.n, item) {
            return Ok(());
        }
        rove(ui, &items(ui, &self.n, bar), Some(item))?;
        // the item itself (a press may have focused a text in it), unless a field in it is typed in
        if ui.focused() != Some(item) && !ui.editing().is_some_and(|e| inside(ui, e, item)) {
            ui.focus(Some(item));
        }
        if !a.name.starts_with(ACTION_PREFIX) && a.node == item {
            self.toolbar_press(ui, bar, item, false)?;
        }
        Ok(())
    }

    /// The focus moved (by code, or Tab): if it is in a toolbar, that item is the Tab stop.
    pub(crate) fn toolbar_focus(&mut self, ui: &mut Ui, focus: NodeId) -> Result<(), Error> {
        match self.toolbar_item(ui, focus) {
            Some((bar, item)) if interactive(ui, &self.n, item) => rove(ui, &items(ui, &self.n, bar), Some(item)),
            _ => Ok(()),
        }
    }

    /// Keys in a toolbar. `own`: the toolbar itself has the key (else a
    /// widget in it did not use it, and only moves count).
    pub(crate) fn toolbar_key(&mut self, ui: &mut Ui, bar: NodeId, key: &Key, own: bool) -> Result<bool, Error> {
        let items = items(ui, &self.n, bar);
        let at = ui.focused().and_then(|f| items.iter().position(|&i| inside(ui, f, i)));
        if let Some(step) = arrow_step(key, Some(vertical(ui, &self.n, bar))) {
            if let Some(i) = step_to(ui, &items, at, step) {
                rove_to(ui, &items, i)?;
            }
            return Ok(true);
        }
        let (true, Key::Enter | Key::Char(' '), Some(i)) = (own, key, at) else { return Ok(false) };
        let item = items[i];
        if is(ui, item, self.n.pack.toolbar_more) {
            self.toolbar_more(ui, item)?;
        } else if crate::tree::type_of(ui, item).and_then(|t| self.n.kind(t)).is_none() {
            // a plain button (widgets in the toolbar take their own keys)
            self.toolbar_press(ui, bar, item, true)?;
        }
        Ok(true)
    }

    /// The overflow button was clicked: a menu of the hidden items.
    pub(crate) fn toolbar_more(&mut self, ui: &mut Ui, more: NodeId) -> Result<(), Error> {
        let Some(bar) = parent(ui, more) else { return Ok(()) };
        let hidden = self.pack.fits.get(&bar).map(|f| f.hidden.clone()).unwrap_or_default();
        // in the order of the toolbar
        let sources: Vec<NodeId> = children(ui, bar).iter().copied().filter(|&c| hidden.contains(&c) && in_menu(ui, &self.n, c)).collect();
        let r = screen_rect(ui, more).ok_or(Error::InvalidHandle { node: more })?;
        let anchor = if vertical(ui, &self.n, bar) { Anchor::Side(r) } else { Anchor::Below(r) };
        self.open_list(ui, more, anchor, ListSpec { sources: &sources, class: "toolbar-popup", role: "menu", item_role: "menuitem", current: None, keep_focus: false })?;
        if let Some(p) = self.popup_node() {
            // a menu list need not be as wide as the button
            ui.set(p, atoms::MIN_WIDTH, Value::Null)?;
        }
        Ok(())
    }

    /// An item was chosen in the overflow menu: press it like a click.
    pub(crate) fn toolbar_choose(&mut self, ui: &mut Ui, more: NodeId, item: NodeId) -> Result<(), Error> {
        let Some(bar) = parent(ui, more) else { return Ok(()) };
        if is(ui, item, self.n.checkbox) || is(ui, item, self.n.toggle) {
            return self.toggle_check(ui, item);
        }
        self.toolbar_press(ui, bar, item, true)
    }

    /// After a layout: hide what does not fit, show the overflow button.
    pub(crate) fn toolbar_frame(&mut self, ui: &mut Ui, bar: NodeId) -> Result<bool, Error> {
        let kids = children(ui, bar).to_vec();
        let Some((&more, rest)) = kids.split_last().filter(|(m, _)| is(ui, **m, self.n.pack.toolbar_more)) else { return Ok(false) };
        // a separator hides with the item after it
        let mut units: Vec<Vec<NodeId>> = Vec::new();
        let mut seps = Vec::new();
        for &c in rest {
            seps.push(c);
            if !is(ui, c, self.n.pack.toolbar_separator) {
                units.push(std::mem::take(&mut seps));
            }
        }
        if !seps.is_empty() {
            units.push(seps);
        }
        let order: Vec<usize> = (0..units.len()).rev().collect();
        let v = vertical(ui, &self.n, bar);
        let changed = self.pack.fits.entry(bar).or_default().run(ui, bar, &units, &order, &[more], v)?;
        if changed {
            // the Tab stop may have gone into the menu: then the first item is
            let items = items(ui, &self.n, bar);
            let stop = tab_stop(ui, &items);
            rove(ui, &items, stop)?;
        }
        Ok(changed)
    }
}
