//! `radio-group` with `radio`s, and `segmented` with `segment`s (a row of
//! buttons of which one is chosen).
//!
//! ```text
//! <radio-group value="solid" on-change="shading">
//!   <radio value="solid">Solid</radio>
//!   <radio value="wire">Wireframe</radio>
//! </radio-group>
//! <segmented value="grid" on-change="view">
//!   <segment value="list"><text>List</text></segment>
//!   <segment value="grid" tooltip="Grid"><svg src="grid"/></segment>
//! </segmented>
//! ```
//!
//! Both are the same control: the group's `value` is the `value` of the
//! chosen item (a radio without `value` uses its text), and the chosen
//! item is `checked` (so CSS can use `:checked`). A click on an item, or
//! the arrow keys (any direction; Home/End), choose an item and send the
//! group's `on-change`. Tab stops at the chosen item only. A radio
//! outside a group only checks itself and sends its own `on-change`.
//!
//! Parts: a radio has a `radio-circle` with a `radio-dot`, and a
//! `radio-label`. A segmented control has a `segmented-thumb` that
//! slides under the chosen segment (give it a `transition` on `left` and
//! `width`; the default look does).

use super::pack::action;
use super::shared::{Placed, Step, arrow_step, cover, rove, rove_to, show_if, step_to, tab_stop};
use super::{Names, Widgets, action as core_action, parts};
use crate::tree::{add_type, children, flag, is, prop, string};
use renderfi::{Context, Error, Key, Kind, NodeId, TypeId, Ui, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    let tip = || vec![s("tooltip", "Text shown after the pointer rests on it."), s("tooltip-key", "Language key of the tooltip.")];
    let value = |doc: &str| s("value", doc);
    let change = || s("on-change", "Action name sent when the user chooses another item.");
    let group = [("on-key", core_action::KEY), ("role", "radiogroup"), ("focusable", "false")];
    let item = |role| [("role", role), ("on-click", action::CHOICE), ("on-hover", core_action::TIP), ("cursor", "pointer"), ("flex-direction", "row"), ("align-items", "center")];
    add_type(ctx, "radio-group", "box", "Radios of which one is chosen.", &[group[0], group[1], group[2], ("flex-direction", "column")],
        [vec![value("The value of the chosen radio."), change()], crate::tree::rules("Form validation: a radio must be chosen.")].concat())?;
    add_type(ctx, "radio", "box", "One choice of a radio-group: a circle and a label.", &item("radio"),
        [vec![value("Stored in the group when chosen. Default: the text."), s("text", "The label."), s("text-key", "Language key of the label."), s("name", "A group the HTML way, for a radio with no radio-group above it: of the radios with this name in one form (or in the page), one is checked."), change()], tip()].concat())?;
    add_type(ctx, "radio-circle", "box", "The circle of a radio. Made by the widget.",
        &[("pointer-events", "none"), ("flex-shrink", "0"), ("justify-content", "center"), ("align-items", "center"), ("width", "14"), ("height", "14")], vec![])?;
    add_type(ctx, "radio-dot", "box", "The dot in the circle of a chosen radio. Made by the widget.", &[("width", "6"), ("height", "6")], vec![])?;
    add_type(ctx, "radio-label", "text", "The text of a radio. Made by the widget.", &[], vec![])?;
    add_type(ctx, "segmented", "box", "A row of segments of which one is chosen (a segmented button).", &[group[0], group[1], group[2], ("flex-direction", "row")],
        vec![value("The value of the chosen segment."), change()])?;
    add_type(ctx, "segment", "box", "One choice of a segmented control. Put a text or an icon inside.",
        &[item("radio").as_slice(), &[("justify-content", "center"), ("flex-shrink", "0")]].concat(), [vec![value("Stored in the group when chosen.")], tip()].concat())?;
    add_type(ctx, "segmented-thumb", "box", "Slides under the chosen segment. Made by the widget.",
        &[("position", "absolute"), ("top", "0"), ("bottom", "0"), ("pointer-events", "none"), ("role", "none")], vec![])?;
    Ok(())
}

/// The value of a radio-group or segmented control.
pub fn value(ui: &Ui, group: NodeId) -> String {
    string(ui, group, ui.context().intern("value"))
}

/// Choose the item with this value. Sends no action.
pub fn set_value(ui: &mut Ui, group: NodeId, value: &str) -> Result<(), Error> {
    ui.set(group, "value", value)?;
    sync_group(ui, &Names::new(ui)?, group)
}

/// The items of a radio-group or segmented control, in order.
pub fn items(ui: &Ui, group: NodeId) -> Vec<NodeId> {
    Names::new(ui).map(|n| items_of(ui, &n, group)).unwrap_or_default()
}

/// The value of an item: its `value`, else its text.
pub fn item_value(ui: &Ui, item: NodeId) -> String {
    let v = string(ui, item, ui.context().intern("value"));
    if v.is_empty() { string(ui, item, atoms::TEXT) } else { v }
}

/// The item type of a group type.
fn item_type(n: &Names, group: TypeId) -> TypeId {
    if group == n.pack.segmented { n.pack.segment } else { n.pack.radio }
}

/// The items below a group (also inside rows and repeats).
fn items_of(ui: &Ui, n: &Names, group: NodeId) -> Vec<NodeId> {
    let Some(ty) = crate::tree::type_of(ui, group) else { return Vec::new() };
    let item = item_type(n, ty);
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = children(ui, group).iter().rev().copied().collect();
    while let Some(c) = stack.pop() {
        if is(ui, c, item) {
            out.push(c);
        } else {
            stack.extend(children(ui, c).iter().rev());
        }
    }
    out
}

/// The group an item belongs to.
fn group_of(ui: &Ui, n: &Names, item: NodeId) -> Option<NodeId> {
    let ty = if is(ui, item, n.pack.segment) { n.pack.segmented } else { n.pack.radio_group };
    crate::tree::ancestors(ui, item).skip(1).find(|&a| is(ui, a, ty))
}

/// The other radios with the `name` of `radio` (none for no name): in its
/// nearest `form` above, else in the whole tree, without a group of their own.
fn named_with(ui: &Ui, n: &Names, radio: NodeId) -> Vec<NodeId> {
    let name_atom = ui.context().intern("name");
    let name = string(ui, radio, name_atom);
    if name.is_empty() {
        return Vec::new();
    }
    let form = ui.context().registry().find(ui.context().intern("form"));
    let top = crate::tree::ancestors(ui, radio).skip(1).find(|&a| form.is_some_and(|f| is(ui, a, f))).or_else(|| ui.context().root());
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = top.into_iter().collect();
    while let Some(c) = stack.pop() {
        if c != radio && is(ui, c, n.pack.radio) && string(ui, c, name_atom) == name && group_of(ui, n, c).is_none() {
            out.push(c);
        }
        stack.extend(children(ui, c));
    }
    out
}

/// A radio's circle and label.
pub(crate) fn sync(ui: &mut Ui, n: &Names, radio: NodeId) -> Result<(), Error> {
    if !parts::built(ui, radio, n.pack.radio_circle) {
        let circle = parts::add(ui, radio, 0, "radio-circle", "")?;
        parts::add(ui, circle, 0, "radio-dot", "")?;
        parts::add(ui, radio, 1, "radio-label", "")?;
    }
    parts::label(ui, radio, parts::part(ui, radio, 1)?)
}

/// A group: check the item with the value, make it the Tab stop.
pub(crate) fn sync_group(ui: &mut Ui, n: &Names, group: NodeId) -> Result<(), Error> {
    // the first sync of a segmented control builds its thumb
    let first = is(ui, group, n.pack.segmented) && !parts::built(ui, group, n.pack.segmented_thumb);
    if first {
        parts::add(ui, group, 0, "segmented-thumb", "")?;
    }
    let value = string(ui, group, n.value);
    let items = items_of(ui, n, group);
    let mut chosen = None;
    for &i in &items {
        let on = chosen.is_none() && !value.is_empty() && item_value(ui, i) == value;
        if on {
            chosen = Some(i);
        }
        if flag(ui, i, atoms::CHECKED) != on {
            ui.set(i, atoms::CHECKED, on)?;
            // the choice the control starts with is no change: its
            // segment has the chosen look at once (no fade of its colour)
            if first {
                ui.finish_transitions(i);
            }
        }
    }
    // the radios of a group with no choice match :indeterminate, as on the web
    if !is(ui, group, n.pack.segmented) {
        for &i in &items {
            if flag(ui, i, atoms::INDETERMINATE) != chosen.is_none() {
                ui.set(i, atoms::INDETERMINATE, chosen.is_none())?;
            }
        }
    }
    // the chosen item is the Tab stop; with none, the one used last
    let stop = chosen.or_else(|| tab_stop(ui, &items));
    rove(ui, &items, stop)
}

/// After a layout: the thumb of a segmented control covers the chosen segment.
pub(crate) fn thumb_frame(ui: &mut Ui, n: &Names, placed: &mut Placed, group: NodeId) -> Result<bool, Error> {
    if !is(ui, group, n.pack.segmented) || !parts::built(ui, group, n.pack.segmented_thumb) {
        return Ok(false);
    }
    let thumb = parts::part(ui, group, 0)?;
    let chosen = items_of(ui, n, group).into_iter().find(|&i| flag(ui, i, atoms::CHECKED));
    show_if(ui, thumb, chosen.is_some())?;
    cover(ui, placed, group, thumb, group, chosen, false)
}

impl Widgets {
    /// A click on an item (or a key chose it): choose it, send `on-change`.
    pub(crate) fn choose_item(&mut self, ui: &mut Ui, item: NodeId) -> Result<(), Error> {
        let Some(group) = group_of(ui, &self.n, item) else {
            // a radio alone: it checks itself, and unchecks the others of its name
            if !flag(ui, item, atoms::CHECKED) {
                let others: Vec<NodeId> = named_with(ui, &self.n, item).into_iter().filter(|&o| flag(ui, o, atoms::CHECKED)).collect();
                for other in others {
                    ui.set(other, atoms::CHECKED, false)?;
                }
                ui.set(item, atoms::CHECKED, true)?;
                self.emit_change(ui, item);
            }
            return Ok(());
        };
        let v = item_value(ui, item);
        if string(ui, group, self.n.value) != v {
            ui.set(group, self.n.value, v)?;
            sync_group(ui, &self.n, group)?;
            self.emit_change(ui, group);
        }
        let items = items_of(ui, &self.n, group);
        if let Some(i) = items.iter().position(|&x| x == item) {
            rove_to(ui, &items, i)?;
        }
        Ok(())
    }

    /// Keys in a group: arrows choose the item before or after.
    pub(crate) fn choice_key(&mut self, ui: &mut Ui, group: NodeId, key: &Key) -> Result<bool, Error> {
        let items = items_of(ui, &self.n, group);
        let at = ui.focused().and_then(|f| items.iter().position(|&i| i == f));
        let step = match key {
            Key::Char(' ') | Key::Enter => {
                if let Some(i) = at {
                    self.choose_item(ui, items[i])?;
                }
                return Ok(true);
            }
            _ => match arrow_step(key, None) {
                Some(s) => s,
                None => return Ok(false),
            },
        };
        let step = if at.is_none() { Step::First } else { step };
        if let Some(i) = step_to(ui, &items, at, step) {
            self.choose_item(ui, items[i])?;
        }
        Ok(true)
    }
}
