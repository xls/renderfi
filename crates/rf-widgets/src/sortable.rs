//! `<sortable>`: a list or grid whose items the user reorders by drag and
//! drop or with the keyboard, and moves to other sortables of the same
//! group (the columns of a kanban board).
//!
//! ```text
//! <sortable id="todo" group="cards" on-reorder="moved" style="flex-direction: column; gap: 6">
//!   <box class="card">Write the docs</box>
//!   <box class="card">Fix the bug</box>
//! </sortable>
//! ```
//!
//! It is made of the building blocks only, like a sortable an app could
//! write itself:
//!
//! - every child is a drag source of the core's drag and drop
//!   (`draggable`, `drag-data`), and the sortable is a drop target
//!   (`on-drop`, `drop-accept` with a MIME type of its group): the core
//!   draws the item under the pointer, scrolls a list near its edge and
//!   ends the drag with Escape;
//! - while the item moves, the other items glide aside with motion
//!   values (springs; no style or layout work), so the gap shows where it
//!   would go; the dragged item matches `:dragging`;
//! - when it is dropped, the sortable moves the node and sends
//!   `on-reorder`.
//!
//! **Keys.** On a focused item (the items take the focus), Space or Enter
//! lifts it (it matches `:dragging`); the arrow keys of the list's axis
//! move it one place; the other arrows move it to the sortable before or
//! after this one in the same group; Space or Enter drops it, and Escape
//! puts it back where it was.
//!
//! **Properties.** `group`: sortables with the same group take each
//! other's items (empty: only its own). `axis`: `y` (a column, the
//! default), `x` (a row) or `grid` (rows of items, in reading order).
//! `on-reorder`: the action sent after a move, with the event "reorder",
//! `target` the moved item, and the payload "from to" (two indexes) or
//! "from to source-id" when it came from another sortable (`source-id` is
//! the `id` of that sortable, or its node handle as a number when it has
//! none). The node has moved already: an app that keeps a model moves its
//! item the same way.
//!
//! An item that has an `on-drag` of its own keeps it, and is not sorted.

use crate::Widgets;
use crate::tree::{add_type, prop, string};
use renderfi::{Action, Context, Error, Key, Kind, MotionChannel, MotionInfo, MotionKind, NodeId, Rect, Ui, Value, atoms};
use std::collections::HashMap;

/// The action names on the parts of a sortable.
pub(crate) mod action {
    /// `on-drag` of the items.
    pub const ITEM: &str = "widget:sort-item";
    /// `on-drop` of the sortable.
    pub const LIST: &str = "widget:sort-list";
    /// `on-key` of the sortable: keys of its focused items.
    pub const KEY: &str = "widget:sort-key";
}

/// The axis items are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Grid,
}

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    add_type(ctx, "sortable", "box", "A list or grid whose items the user reorders by drag and drop or with the keys, and moves to other sortables of its group.",
        &[("on-drop", action::LIST), ("on-key", action::KEY), ("role", "list")],
        vec![
            prop("group", Kind::String, "", "Sortables with the same group take each other's items. Empty: only its own."),
            prop("axis", Kind::String, "y", "How the items are laid out: y (a column), x (a row) or grid (rows, in reading order)."),
            prop("on-reorder", Kind::String, "", "Action name sent (event 'reorder') after an item moved: target is the item, the payload 'from to', or 'from to source-id' from another sortable."),
        ])?;
    Ok(())
}

/// The MIME type of the items of a sortable: one per group, or one per
/// sortable without a group.
fn mime_of(ui: &Ui, list: NodeId) -> String {
    let group = string(ui, list, ui.context().intern("group"));
    if group.trim().is_empty() { format!("application/x-rf-sortable-n{}", list.0) } else { format!("application/x-rf-sortable-{}", group.trim()) }
}

fn axis_of(ui: &Ui, list: NodeId) -> Axis {
    match string(ui, list, ui.context().intern("axis")).trim() {
        "x" => Axis::X,
        "grid" => Axis::Grid,
        _ => Axis::Y,
    }
}

/// Make the children of `list` drag sources of its group, and the list a
/// drop target for it. [`Widgets`] calls it when the list or its children
/// changed.
pub fn sync(ui: &mut Ui, list: NodeId) -> Result<(), Error> {
    let mime = mime_of(ui, list);
    if string(ui, list, atoms::DROP_ACCEPT) != mime {
        ui.set(list, atoms::DROP_ACCEPT, mime.as_str())?;
    }
    for item in crate::tree::children(ui, list).to_vec() {
        let own = ui.context().get_set(item, atoms::ON_DRAG).and_then(Value::as_str).is_some_and(|s| s != action::ITEM && !s.is_empty());
        if own {
            continue;
        }
        let data = format!("{mime} {}", item.0);
        if string(ui, item, atoms::DRAG_DATA) != data {
            ui.set(item, atoms::DRAG_DATA, data.as_str())?;
        }
        for (p, v) in [(atoms::DRAGGABLE, Value::Bool(true)), (atoms::ON_DRAG, Value::from(action::ITEM))] {
            if ui.context().get_set(item, p) != Some(&v) {
                ui.set(item, p, v)?;
            }
        }
        if ui.context().get_set(item, atoms::FOCUSABLE).is_none() {
            ui.set(item, atoms::FOCUSABLE, true)?;
            ui.set(item, atoms::ROLE, "listitem")?;
        }
    }
    Ok(())
}

/// An item that is lifted: dragged by the pointer, or by the keys.
#[derive(Clone, Debug)]
struct Lift {
    item: NodeId,
    /// Where it was: the sortable and the index.
    from: (NodeId, usize),
    /// Where it would go now.
    to: Option<(NodeId, usize)>,
    keys: bool,
}

/// The state of the sortables of a [`Widgets`].
#[derive(Default)]
pub(crate) struct Sorting {
    lift: Option<Lift>,
    /// The offsets the items glide to now (only those not at rest).
    shifted: HashMap<NodeId, (f32, f32)>,
}

impl Widgets {
    /// The sortables' own actions: drags of items, drops on lists, keys.
    pub(crate) fn sort_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        match (&*a.name, a.event) {
            (action::ITEM, "drag-start") => {
                let Some(list) = crate::tree::parent(ui, a.node) else { return Ok(()) };
                let index = index_in(ui, list, a.node);
                self.sorting.lift = Some(Lift { item: a.node, from: (list, index), to: Some((list, index)), keys: false });
            }
            (action::ITEM, "drag") => {
                let Some(lift) = self.sorting.lift.clone() else { return Ok(()) };
                let to = ui.drop_target().filter(|&t| is_sortable(ui, t)).map(|list| (list, slot_at(ui, list, lift.item, a.x, a.y)));
                if to != lift.to {
                    if let Some(l) = self.sorting.lift.as_mut() {
                        l.to = to;
                    }
                    self.sort_shift(ui)?;
                }
            }
            (action::LIST, "drop") => {
                let Some(lift) = self.sorting.lift.take() else { return Ok(()) };
                let list = a.node;
                let to = slot_at(ui, list, lift.item, a.x, a.y);
                self.sort_settle(ui, true)?;
                self.sort_move(ui, &lift, list, to)?;
            }
            (action::ITEM, "drag-end" | "drag-cancel") => {
                if let Some(lift) = self.sorting.lift.take() {
                    // not dropped on a sortable: everything glides back
                    ui.set_motion(&MotionInfo { node: lift.item, channel: MotionChannel::Opacity, kind: MotionKind::Set, to: 1.0, ..Default::default() })?;
                    self.sort_settle(ui, false)?;
                }
            }
            (action::KEY, "key") => {
                if let Some(key) = &a.key {
                    self.sort_key(ui, a.target, key)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A key on an item of a sortable (see the module docs).
    fn sort_key(&mut self, ui: &mut Ui, target: NodeId, key: &Key) -> Result<(), Error> {
        let Some(item) = crate::tree::ancestors(ui, target).find(|&n| crate::tree::parent(ui, n).is_some_and(|p| is_sortable(ui, p))) else { return Ok(()) };
        let Some(list) = crate::tree::parent(ui, item) else { return Ok(()) };
        let lifted = self.sorting.lift.as_ref().is_some_and(|l| l.keys && l.item == item);
        match key {
            Key::Char(' ') | Key::Enter if !lifted => {
                let index = index_in(ui, list, item);
                self.sorting.lift = Some(Lift { item, from: (list, index), to: Some((list, index)), keys: true });
                ui.set_dragging(item, true);
            }
            Key::Char(' ') | Key::Enter => {
                let lift = self.sorting.lift.take().expect("lifted");
                ui.set_dragging(item, false);
                let to = index_in(ui, list, item);
                self.sort_report(ui, &lift, list, to);
            }
            Key::Escape if lifted => {
                let lift = self.sorting.lift.take().expect("lifted");
                ui.set_dragging(item, false);
                ui.insert_child(lift.from.0, lift.from.1, item)?;
                ui.focus(Some(item));
            }
            Key::Up | Key::Down | Key::Left | Key::Right if lifted => {
                let axis = axis_of(ui, list);
                let along = match (axis, key) {
                    (Axis::Y, Key::Up) | (Axis::X | Axis::Grid, Key::Left) => Some(-1),
                    (Axis::Y, Key::Down) | (Axis::X | Axis::Grid, Key::Right) => Some(1),
                    _ => None,
                };
                let index = index_in(ui, list, item);
                match along {
                    Some(by) => {
                        let count = crate::tree::children(ui, list).len();
                        let to = (index as i64 + by).clamp(0, count as i64 - 1) as usize;
                        ui.insert_child(list, to, item)?;
                    }
                    None => {
                        // across: the sortable before or after this one in its group
                        let forward = matches!(key, Key::Right | Key::Down);
                        if let Some(other) = neighbour(ui, list, forward) {
                            let count = crate::tree::children(ui, other).len();
                            ui.insert_child(other, index.min(count), item)?;
                        }
                    }
                }
                ui.focus(Some(item));
            }
            _ => {}
        }
        Ok(())
    }

    /// Glide the items aside for where the lifted item would go now.
    fn sort_shift(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(lift) = self.sorting.lift.clone() else { return Ok(()) };
        let mut want: HashMap<NodeId, (f32, f32)> = HashMap::new();
        let (from_list, from) = lift.from;
        match lift.to {
            Some((list, to)) if list == from_list => {
                // one list: the items between the old and the new place move by one
                let slots = slots(ui, list);
                let items = crate::tree::children(ui, list).to_vec();
                for (j, &n) in items.iter().enumerate() {
                    let new = if n == lift.item {
                        to
                    } else {
                        let without = if j > from { j - 1 } else { j };
                        if without >= to { without + 1 } else { without }
                    };
                    want.insert(n, delta(&slots, j, new));
                }
            }
            Some((list, to)) => {
                // the source closes its gap, the target opens one
                let slots_from = slots(ui, from_list);
                for (j, &n) in crate::tree::children(ui, from_list).to_vec().iter().enumerate() {
                    if j > from {
                        want.insert(n, delta(&slots_from, j, j - 1));
                    }
                }
                let slots_to = slots(ui, list);
                for (j, &n) in crate::tree::children(ui, list).to_vec().iter().enumerate() {
                    if j >= to {
                        want.insert(n, delta(&slots_to, j, j + 1));
                    }
                }
                want.insert(lift.item, (0.0, 0.0));
            }
            None => {}
        }
        // the item is hidden while it is over another sortable (its
        // picture follows the pointer)
        let away = lift.to.is_some_and(|(l, _)| l != from_list);
        ui.set_motion(&MotionInfo { node: lift.item, channel: MotionChannel::Opacity, kind: MotionKind::Set, to: if away { 0.0 } else { 1.0 }, ..Default::default() })?;
        // the items that glide no more go back
        for &n in self.sorting.shifted.keys() {
            want.entry(n).or_insert((0.0, 0.0));
        }
        for (n, (x, y)) in want {
            let now = self.sorting.shifted.get(&n).copied().unwrap_or((0.0, 0.0));
            if now == (x, y) || ui.context().node(n).is_none() {
                continue;
            }
            for (channel, to) in [(MotionChannel::TranslateX, x), (MotionChannel::TranslateY, y)] {
                ui.set_motion(&MotionInfo { node: n, channel, kind: MotionKind::Spring, to, stiffness: 400.0, damping: 40.0, ..Default::default() })?;
            }
            if (x, y) == (0.0, 0.0) {
                self.sorting.shifted.remove(&n);
            } else {
                self.sorting.shifted.insert(n, (x, y));
            }
        }
        Ok(())
    }

    /// The drag is over: the items glide back (`dropped`: jump back, the
    /// layout has their new places now).
    fn sort_settle(&mut self, ui: &mut Ui, dropped: bool) -> Result<(), Error> {
        let kind = if dropped { MotionKind::Set } else { MotionKind::Spring };
        for (n, _) in std::mem::take(&mut self.sorting.shifted) {
            if ui.context().node(n).is_none() {
                continue;
            }
            for channel in [MotionChannel::TranslateX, MotionChannel::TranslateY] {
                ui.set_motion(&MotionInfo { node: n, channel, kind, to: 0.0, ..Default::default() })?;
            }
        }
        Ok(())
    }

    /// Drop the lifted item into `list` at `to`: move the node, then tell the app.
    fn sort_move(&mut self, ui: &mut Ui, lift: &Lift, list: NodeId, to: usize) -> Result<(), Error> {
        ui.clear_motion(lift.item);
        ui.insert_child(list, to, lift.item)?;
        self.sort_report(ui, lift, list, to);
        Ok(())
    }

    /// Send `on-reorder` of `list` for a move of `lift` to `to`.
    fn sort_report(&mut self, ui: &Ui, lift: &Lift, list: NodeId, to: usize) {
        let (from_list, from) = lift.from;
        if from_list == list && from == to {
            return;
        }
        let Some(mut a) = crate::widgets::action_for(ui, list, ui.context().intern("on-reorder"), "reorder") else { return };
        a.target = lift.item;
        a.payload = if from_list == list {
            Value::from(format!("{from} {to}"))
        } else {
            // (a sortable without an id is named by its node handle)
            let id = string(ui, from_list, atoms::ID);
            Value::from(format!("{from} {to} {}", if id.is_empty() { from_list.0.to_string() } else { id }))
        };
        self.out.push(a);
    }
}

/// The node is a sortable.
fn is_sortable(ui: &Ui, node: NodeId) -> bool {
    crate::tree::is_a(ui, node, "sortable")
}

fn index_in(ui: &Ui, list: NodeId, item: NodeId) -> usize {
    crate::tree::children(ui, list).iter().position(|&c| c == item).unwrap_or(0)
}

/// The sortable before or after `list` in the tree, of the same group.
fn neighbour(ui: &Ui, list: NodeId, forward: bool) -> Option<NodeId> {
    let group = string(ui, list, ui.context().intern("group"));
    if group.trim().is_empty() {
        return None;
    }
    let root = ui.context().root()?;
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if is_sortable(ui, n) && string(ui, n, ui.context().intern("group")) == group {
            all.push(n);
        }
        stack.extend(crate::tree::children(ui, n).iter().rev());
    }
    let at = all.iter().position(|&n| n == list)?;
    if forward { all.get(at + 1).copied() } else { at.checked_sub(1).and_then(|i| all.get(i).copied()) }
}

/// Where the items of `list` are laid out (screen coordinates, without
/// the glides of motion values), and one more place after the last.
fn slots(ui: &Ui, list: NodeId) -> Vec<Rect> {
    let mut out: Vec<Rect> = crate::tree::children(ui, list).iter().filter_map(|&c| at_rest(ui, c)).collect();
    let next = match out.len() {
        0 => None,
        1 => {
            // one item: the next place is one item and one gap further
            let r = out[0];
            let gap = ui.layout(list).map_or((0.0, 0.0), |l| (l.style.layout.gap.width, l.style.layout.gap.height));
            Some(match axis_of(ui, list) {
                Axis::X => Rect::new(r.x + r.width + gap.0, r.y, r.width, r.height),
                _ => Rect::new(r.x, r.y + r.height + gap.1, r.width, r.height),
            })
        }
        n => {
            let (a, b) = (out[n - 2], out[n - 1]);
            Some(Rect::new(2.0 * b.x - a.x, 2.0 * b.y - a.y, b.width, b.height))
        }
    };
    out.extend(next);
    out
}

/// The screen rectangle of `node` without its motion values.
fn at_rest(ui: &Ui, node: NodeId) -> Option<Rect> {
    let r = ui.screen_rect(node)?;
    let (tx, ty) = (ui.motion_value(node, MotionChannel::TranslateX).0, ui.motion_value(node, MotionChannel::TranslateY).0);
    Some(Rect::new(r.x - tx, r.y - ty, r.width, r.height))
}

/// The offset that takes slot `from` to slot `to`.
fn delta(slots: &[Rect], from: usize, to: usize) -> (f32, f32) {
    match (slots.get(from), slots.get(to)) {
        (Some(a), Some(b)) => (b.x - a.x, b.y - a.y),
        _ => (0.0, 0.0),
    }
}

/// The index `item` would get in `list` if it were dropped at (x, y): the
/// number of the other items before the point.
fn slot_at(ui: &Ui, list: NodeId, item: NodeId, x: f32, y: f32) -> usize {
    let axis = axis_of(ui, list);
    crate::tree::children(ui, list)
        .iter()
        .filter(|&&c| c != item)
        .filter_map(|&c| at_rest(ui, c))
        .filter(|r| {
            let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
            match axis {
                Axis::Y => cy < y,
                Axis::X => cx < x,
                // rows: an item of a row above, or of this row to the left
                Axis::Grid => r.y + r.height <= y || (r.y <= y && cx < x),
            }
        })
        .count()
}

