//! Helpers the widgets of the second pack share: roving focus (one Tab
//! stop for a group of items), arrow-key steps, an indicator that covers
//! the chosen item, and fitting items into a bar with an overflow button.

use crate::tree::{flag, show};
use renderfi::{Error, Key, NodeId, Ui, Value, atoms};
use std::collections::{HashMap, HashSet};

/// Where an arrow key moves in a list of items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Prev,
    Next,
    First,
    Last,
}

/// The step a key makes. `vertical`: Some(false) takes only Left/Right,
/// Some(true) only Up/Down, None both. Home and End always count.
pub(crate) fn arrow_step(key: &Key, vertical: Option<bool>) -> Option<Step> {
    let rows = vertical != Some(true);
    let cols = vertical != Some(false);
    Some(match key {
        Key::Home => Step::First,
        Key::End => Step::Last,
        Key::Left if rows => Step::Prev,
        Key::Right if rows => Step::Next,
        Key::Up if cols => Step::Prev,
        Key::Down if cols => Step::Next,
        _ => return None,
    })
}

/// The index `step` goes to from `from`, wrapping around and skipping
/// disabled items. None when every item is disabled.
pub(crate) fn step_to(ui: &Ui, items: &[NodeId], from: Option<usize>, step: Step) -> Option<usize> {
    let n = items.len();
    let (mut at, back) = match step {
        Step::First => (None, false),
        Step::Last => (None, true),
        Step::Prev => (from, true),
        Step::Next => (from, false),
    };
    for _ in 0..n {
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        if !flag(ui, items[next], atoms::DISABLED) {
            return Some(next);
        }
        at = Some(next);
    }
    None
}

/// Make `active` the only item of `items` that Tab stops at (roving
/// focus); the others still take clicks. None, or an item not in the
/// list: the first item that is not disabled.
pub(crate) fn rove(ui: &mut Ui, items: &[NodeId], active: Option<NodeId>) -> Result<(), Error> {
    let active = active.filter(|a| items.contains(a)).or_else(|| step_to(ui, items, None, Step::First).map(|i| items[i]));
    for &item in items {
        let on = Value::Bool(Some(item) == active);
        if ui.context().get_set(item, atoms::FOCUSABLE) != Some(&on) {
            ui.set(item, atoms::FOCUSABLE, on)?;
        }
    }
    Ok(())
}

/// The item of `items` that Tab stops at now.
pub(crate) fn tab_stop(ui: &Ui, items: &[NodeId]) -> Option<NodeId> {
    items.iter().copied().find(|&i| ui.context().get_set(i, atoms::FOCUSABLE) == Some(&Value::Bool(true)))
}

/// Make `items[i]` the Tab stop and give it the focus.
pub(crate) fn rove_to(ui: &mut Ui, items: &[NodeId], i: usize) -> Result<(), Error> {
    rove(ui, items, Some(items[i]))?;
    ui.focus(Some(items[i]));
    Ok(())
}

/// Add or remove a class, without touching the node when it is right.
pub(crate) fn class_if(ui: &mut Ui, node: NodeId, class: &str, on: bool) -> Result<(), Error> {
    if ui.has_class(node, class) == on {
        return Ok(());
    }
    ui.set_class(node, class, on)
}

/// The pixels set on a node for a length property (`left`, `width`):
/// the node keeps them as a length. `None`: not set, or not in pixels.
fn px_of(ui: &Ui, node: NodeId, prop: renderfi::Atom) -> Option<f32> {
    match ui.context().get_set(node, prop)? {
        Value::Length(l) if l.unit == renderfi::LengthUnit::Px => Some(l.value),
        v => v.as_f32(),
    }
}

/// The node has `v` pixels set for `prop`, or within a tiny bit of it.
fn has_px(ui: &Ui, node: NodeId, prop: renderfi::Atom, v: f32) -> bool {
    px_of(ui, node, prop).is_some_and(|o| (o - v).abs() < 0.25)
}

/// Set a number property when it differs by more than a tiny bit.
fn set_px(ui: &mut Ui, node: NodeId, prop: renderfi::Atom, v: f32) -> Result<bool, Error> {
    if has_px(ui, node, prop, v) {
        return Ok(false);
    }
    ui.set(node, prop, v)?;
    Ok(true)
}

/// Which indicators have a place (see [`cover`]).
#[derive(Default)]
pub(crate) struct Placed {
    /// The owners (tabs, segmented controls) whose indicator has a place.
    owners: HashSet<NodeId>,
    /// The ones that got their first place since the widgets last came to
    /// rest: the layout may still move what they cover (scroll arrows
    /// that show, a row that wraps), and that is no move of the indicator.
    fresh: Vec<NodeId>,
}

impl Placed {
    /// Forget the owners that `live` does not name.
    pub(crate) fn retain(&mut self, live: impl Fn(NodeId) -> bool) {
        self.owners.retain(|n| live(*n));
        self.fresh.retain(|n| live(*n));
    }

    /// The widgets came to rest (a frame changed nothing): from now on a
    /// new place of an indicator is a move.
    pub(crate) fn rest(&mut self) {
        if !self.fresh.is_empty() {
            self.fresh.clear();
        }
    }
}

/// Put `ind` (absolutely placed in `container`) over `target` along the
/// axis: the same left and width, or top and height when `vertical`. With
/// a `transition` on those it slides. Returns true if it moved.
///
/// `placed` holds the owners whose indicator has a place. The first place
/// of an indicator is no move: it shows there at once, with no slide from
/// where the layout put it before. The same after it was hidden (no
/// `target`, or the owner has no place on the page: it or a node above
/// it is `display: none`). Later changes slide.
pub(crate) fn cover(ui: &mut Ui, placed: &mut Placed, owner: NodeId, ind: NodeId, container: NodeId, target: Option<NodeId>, vertical: bool) -> Result<bool, Error> {
    // (the nodes inside a `display: none` node keep their old layout)
    let (Some(c), Some(t)) = (ui.layout(container).filter(|_| ui.is_displayed(container)), target.and_then(|t| ui.layout(t))) else {
        if !placed.owners.is_empty() {
            placed.owners.remove(&owner);
        }
        return Ok(false);
    };
    // insets count from inside the border (the padding box)
    let b = &c.style.layout.border;
    let (pos, size) = if vertical { (t.rect.y - c.rect.y - b.top, t.rect.height) } else { (t.rect.x - c.rect.x - b.left, t.rect.width) };
    let (p, s) = if vertical { (atoms::TOP, atoms::HEIGHT) } else { (atoms::LEFT, atoms::WIDTH) };
    if placed.owners.insert(owner) {
        placed.fresh.push(owner);
    }
    // (while its owner is fresh, a new place is still no move)
    if !placed.fresh.is_empty() && placed.fresh.contains(&owner) && !(has_px(ui, ind, p, pos) && has_px(ui, ind, s, size)) {
        ui.finish_transitions(ind);
    }
    Ok(set_px(ui, ind, p, pos)? | set_px(ui, ind, s, size)?)
}

/// True if the node's `display` (set on it or by its type) is not `none`.
fn displayed(ui: &Ui, node: NodeId) -> bool {
    ui.get(node, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE))
}

/// True if the node is laid out and not `display: none`.
pub(crate) fn shown(ui: &Ui, node: NodeId) -> bool {
    ui.layout(node).is_some() && displayed(ui, node)
}

/// Show or hide a node, without touching it when it is right.
pub(crate) fn show_if(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    if displayed(ui, node) == on {
        return Ok(());
    }
    show(ui, node, on)
}

/// Fits a row (or column) of items into a bar. Items that do not fit are
/// hidden, from the end of a given order, and an overflow button shows.
#[derive(Default)]
pub(crate) struct Fit {
    /// Room each node takes along the bar (its size, its margins and the
    /// gap after it), measured while it showed. A node that grows (a
    /// spacer) counts without its size.
    adv: HashMap<NodeId, f32>,
    /// The nodes this hid.
    pub hidden: Vec<NodeId>,
    /// Room the overflow button takes.
    more: Option<f32>,
}

/// Room a button takes before it was ever shown.
const MORE_GUESS: f32 = 24.0;

impl Fit {
    /// Hide what does not fit. `units` are groups of nodes in bar order (a
    /// group hides as one, like a separator with the item after it).
    /// `order` lists the units that may hide, the first to go first.
    /// `more` is the overflow button (and what goes with it). Nodes the app
    /// hid itself are left alone. Returns true if something changed.
    pub(crate) fn run(&mut self, ui: &mut Ui, bar: NodeId, units: &[Vec<NodeId>], order: &[usize], more: &[NodeId], vertical: bool) -> Result<bool, Error> {
        let Some(l) = ui.layout(bar) else { return Ok(false) };
        let gap = if vertical { l.style.layout.gap.height } else { l.style.layout.gap.width };
        // every node counts the gap after it; the last one needs none
        let room = gap + if vertical { l.content.height } else { l.content.width };
        let along = |r: renderfi::Rect| if vertical { (r.y, r.height) } else { (r.x, r.width) };
        // nodes the app hid are not there at all
        let present: Vec<NodeId> = units.iter().flatten().copied().filter(|&n| ui.layout(n).is_some() && (shown(ui, n) || self.hidden.contains(&n))).collect();
        // measure the nodes that show, from where the next one starts
        for (k, &n) in present.iter().enumerate() {
            if !shown(ui, n) {
                continue;
            }
            let Some(nl) = ui.layout(n) else { continue };
            let (start, size) = along(nl.rect);
            let grow = nl.style.layout.flex_grow > 0.0;
            let next = present.get(k + 1).filter(|&&m| shown(ui, m)).and_then(|&m| ui.layout(m));
            let adv = match next {
                Some(m) => along(m.rect).0 - start - if grow { size } else { 0.0 },
                None if self.adv.contains_key(&n) && present.get(k + 1).is_some() => continue,
                None => if grow { gap } else { size + gap },
            };
            self.adv.insert(n, adv.max(0.0));
        }
        let more_size: f32 = more.iter().filter(|&&m| shown(ui, m)).filter_map(|&m| ui.layout(m)).map(|m| along(m.rect).1 + gap).sum();
        if more_size > 0.0 {
            self.more = Some(more_size);
        }
        let adv = |n: &NodeId| self.adv.get(n).copied().unwrap_or(0.0);
        let unit_adv = |u: &Vec<NodeId>| u.iter().filter(|n| present.contains(n)).map(adv).sum::<f32>();
        let mut total: f32 = units.iter().map(unit_adv).sum();
        let mut hide = Vec::new();
        if total > room + 0.5 {
            let budget = room - self.more.unwrap_or(MORE_GUESS);
            for &u in order {
                if total <= budget + 0.5 {
                    break;
                }
                total -= unit_adv(&units[u]);
                hide.extend(units[u].iter().copied().filter(|n| present.contains(n)));
            }
        }
        if hide == self.hidden {
            return Ok(false);
        }
        for &n in self.hidden.iter().filter(|n| !hide.contains(n)) {
            show(ui, n, true)?;
        }
        for &n in hide.iter().filter(|n| !self.hidden.contains(n)) {
            show(ui, n, false)?;
        }
        for &m in more {
            show_if(ui, m, !hide.is_empty())?;
        }
        self.hidden = hide;
        Ok(true)
    }
}

/// A keyboard hint for the text field inside a widget (`inputmode`,
/// `enterkeyhint`, `autocapitalize`, ...): the value the page set on the
/// widget, else `default`. Set only when it changed.
pub(crate) fn keyboard_hint(ui: &mut Ui, widget: NodeId, editor: NodeId, name: &str, default: &str) -> Result<(), Error> {
    let text = |ui: &Ui, node: NodeId| ui.get(node, name).ok().and_then(|v| v.as_str().map(str::to_string));
    let want = text(ui, widget).unwrap_or_else(|| default.to_string());
    if text(ui, editor).as_deref() != Some(want.as_str()) {
        ui.set(editor, name, want.as_str())?;
    }
    Ok(())
}
