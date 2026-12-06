//! The lens: the indicator of a segmented control (`segmented-thumb`) and
//! of a tab strip (`tab-indicator`) that a press lifts and a drag moves,
//! as the selection of an iOS 26 tab bar.
//!
//! - A press on the control lifts the indicator (class `lifted`) and moves
//!   it to the pressed item. The release of a tap takes the class away;
//!   the click chooses the item as before.
//! - A drag along the control (a pan along x: a mouse or a finger) holds
//!   the indicator under the pointer (classes `lifted` and `dragging`):
//!   its middle follows the pointer, a little past the first and the last
//!   item, and its width blends between the widths of the items next to
//!   it. The item nearest to its middle has the class `lensed`. The
//!   release chooses that item (the segment's value, the tab's page; the
//!   control sends `on-change`) and the indicator settles on it.
//! - Each move gives the indicator the class `forward` (it went right)
//!   or `backward` (left), see `shared::cover`.
//!
//! The look is CSS: a skin with no rules for the classes gets an
//! indicator that follows the press. The Liquid Glass skin makes the
//! lifted indicator a lens of glass over the items, with springs.
//!
//! A control whose items do not fit scrolls sideways (a segmented control
//! with the class `scrolls`, a tab list with its arrows): its drags scroll
//! it, and only a press lifts the indicator.

use super::shared::{class_if, cover, span_in};
use super::{Names, Widgets, parts};
use crate::tree::{children, flag, is, local_point, parent};
use renderfi::{Action, Error, NodeId, PointerButton, Ui, atoms};

/// How far the middle of the lens goes past the middle of the first or
/// the last item while dragged (it gives a little, like rubber).
const OVERSHOOT: f32 = 10.0;

/// What the pointer does to one control's lens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lens {
    /// The item under the press.
    pressed: Option<usize>,
    /// While a drag holds it: the pointer, along x in the container's
    /// padding box (not scrolled).
    at: Option<f32>,
}

impl Lens {
    fn lifted(&self) -> bool {
        self.pressed.is_some() || self.at.is_some()
    }
}

/// The parts of a control with a lens.
pub(crate) struct Parts {
    /// The segmented control, or the tabs.
    pub owner: NodeId,
    /// The node the indicator is placed in: the control, or the tab list.
    pub container: NodeId,
    pub items: Vec<NodeId>,
    pub ind: NodeId,
    /// The chosen item.
    pub chosen: Option<usize>,
}

/// The spans of the items in the container (left edge and width).
fn spans(ui: &Ui, p: &Parts) -> Option<Vec<(f32, f32)>> {
    p.items.iter().map(|&i| span_in(ui, p.container, i)).collect()
}

/// The span of a lens whose middle is at `x`, and the item nearest to it.
fn span_at(spans: &[(f32, f32)], x: f32) -> Option<((f32, f32), usize)> {
    let mid = |s: &(f32, f32)| s.0 + s.1 / 2.0;
    let (first, last) = (spans.first()?, spans.last()?);
    let (lo, hi) = (mid(first).min(mid(last)), mid(first).max(mid(last)));
    let x = x.clamp(lo - OVERSHOOT, hi + OVERSHOOT);
    let nearest = (0..spans.len()).min_by(|&a, &b| (mid(&spans[a]) - x).abs().total_cmp(&(mid(&spans[b]) - x).abs()))?;
    // the width: blended between the two items around the middle
    let mut width = spans[nearest].1;
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| mid(&spans[a]).total_cmp(&mid(&spans[b])));
    for w in order.windows(2) {
        let (a, b) = (&spans[w[0]], &spans[w[1]]);
        if x >= mid(a) && x <= mid(b) && mid(b) > mid(a) {
            let t = (x - mid(a)) / (mid(b) - mid(a));
            width = a.1 + (b.1 - a.1) * t;
        }
    }
    Some(((x - width / 2.0, width), nearest))
}

/// Place the indicator of a control: over the chosen item, or where the
/// pointer holds it; and the classes of the lens. True if it moved.
pub(crate) fn place(ui: &mut Ui, placed: &mut super::shared::Placed, p: &Parts, lens: Option<&Lens>) -> Result<bool, Error> {
    let lens = lens.copied().unwrap_or_default();
    let spans = spans(ui, p);
    let (span, under) = match (lens.at, &spans) {
        (Some(x), Some(s)) => match span_at(s, x) {
            Some((span, i)) => (Some(span), Some(i)),
            None => (None, None),
        },
        _ => {
            let i = lens.pressed.or(p.chosen);
            (i.and_then(|i| spans.as_ref()?.get(i).copied()), lens.pressed)
        }
    };
    class_if(ui, p.ind, "lifted", lens.lifted() && span.is_some())?;
    class_if(ui, p.ind, "dragging", lens.at.is_some() && span.is_some())?;
    for (k, &item) in p.items.iter().enumerate() {
        class_if(ui, item, "lensed", under == Some(k))?;
    }
    cover(ui, placed, p.owner, p.ind, p.container, span)
}

impl Widgets {
    /// The parts of the control that `node` (a segmented control or a tab
    /// list) belongs to.
    pub(crate) fn lens_parts(&self, ui: &Ui, node: NodeId) -> Option<Parts> {
        lens_parts(ui, &self.n, node)
    }

    /// A press, a drag or a release on a control with a lens.
    pub(crate) fn lens_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(p) = self.lens_parts(ui, a.node) else { return Ok(()) };
        // the pointer along x in the container's padding box, not scrolled
        let x = local_point(ui, p.container, a.x, a.y).zip(ui.layout(p.container)).map(|(((x, _), _), l)| x - l.style.layout.border.left + ui.scroll_offset(p.container).0);
        let scrolls = scrolls(ui, &self.n, &p);
        let mut lens = self.pack.lens.get(&p.owner).copied().unwrap_or_default();
        let mut choose = None;
        match a.event {
            "press" if a.button == PointerButton::Primary => {
                let spans = spans(ui, &p);
                lens = Lens { pressed: x.zip(spans).and_then(|(x, s)| (0..s.len()).find(|&i| x >= s[i].0 && x < s[i].0 + s[i].1)), at: None };
                if lens.pressed.is_some_and(|i| flag(ui, p.items[i], atoms::DISABLED)) {
                    lens.pressed = None;
                }
            }
            "pan-start" | "pan" if !scrolls && lens.pressed.is_some() => lens.at = x,
            "pan-end" | "release" if lens.at.is_some() => {
                choose = spans(ui, &p).and_then(|s| span_at(&s, lens.at.unwrap_or(0.0))).map(|(_, i)| i);
                lens = Lens::default();
            }
            "release" | "cancel" | "pan-cancel" => lens = Lens::default(),
            _ => return Ok(()),
        }
        if lens == Lens::default() {
            self.pack.lens.remove(&p.owner);
        } else {
            self.pack.lens.insert(p.owner, lens);
        }
        // the release chooses the item under the lens (not a disabled one)
        if let Some(i) = choose.filter(|&i| Some(i) != p.chosen && !flag(ui, p.items[i], atoms::DISABLED)) {
            if is(ui, p.owner, self.n.pack.tabs) {
                self.show_tab(ui, p.owner, i)?;
            } else {
                self.choose_item(ui, p.items[i])?;
            }
        }
        let p = self.lens_parts(ui, a.node).unwrap_or(p);
        let lens = self.pack.lens.get(&p.owner).copied();
        place(ui, &mut self.pack.placed, &p, lens.as_ref())?;
        Ok(())
    }
}

/// Does the control scroll sideways (its items do not fit)?
fn scrolls(ui: &Ui, n: &Names, p: &Parts) -> bool {
    if is(ui, p.owner, n.pack.tabs) {
        ui.layout(p.container).is_some_and(|l| l.content_size.0 > l.rect.width + 0.5)
    } else {
        ui.has_class(p.owner, "scrolls")
    }
}

/// See [`Widgets::lens_parts`].
pub(crate) fn lens_parts(ui: &Ui, n: &Names, node: NodeId) -> Option<Parts> {
    if is(ui, node, n.pack.segmented) {
        if !parts::built(ui, node, n.pack.segmented_thumb) {
            return None;
        }
        let items = super::radio::items(ui, node);
        let chosen = items.iter().position(|&i| flag(ui, i, atoms::CHECKED));
        return Some(Parts { owner: node, container: node, ind: parts::part(ui, node, 0).ok()?, items, chosen });
    }
    // a tab list: its tabs are two up
    let tabs = parent(ui, parent(ui, node)?)?;
    if !is(ui, tabs, n.pack.tabs) {
        return None;
    }
    let kids = children(ui, node);
    let (&ind, buttons) = kids.split_last()?;
    let chosen = (!buttons.is_empty()).then(|| super::tabs::active(ui, tabs).min(buttons.len() - 1));
    Some(Parts { owner: tabs, container: node, items: buttons.to_vec(), ind, chosen })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lens_follows_the_pointer_and_blends_the_widths() {
        let spans = [(0.0, 40.0), (40.0, 80.0), (120.0, 40.0)];
        // on the middle of an item: that item, its width
        assert_eq!(span_at(&spans, 80.0), Some(((40.0, 80.0), 1)));
        // half way between the first and the second middle (20 and 80)
        let ((x, w), i) = span_at(&spans, 50.0).unwrap();
        assert_eq!(w, 60.0);
        assert_eq!(x, 20.0);
        // (a tie goes to the first)
        assert_eq!(i, 0);
        // past the ends it gives only a little
        assert_eq!(span_at(&spans, -100.0).unwrap().0.0, 20.0 - OVERSHOOT - 20.0);
        assert_eq!(span_at(&spans, 1000.0).unwrap().1, 2);
        assert_eq!(span_at(&[], 10.0), None);
    }
}
