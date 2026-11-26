//! Tooltips: a node with a `tooltip` (or `tooltip-key`) property shows that
//! text after the pointer rests on it for [`TOOLTIP_DELAY`] seconds.
//!
//! ```text
//! <button class="tool" tooltip="Move (G)" tooltip-key="tip.move">...</button>
//! ```
//!
//! Unknown attributes are errors in markup, so `tooltip` is a property of
//! the widget types and of `button` (a box with a tooltip). The tooltip
//! goes under the node, or above it when there is no room. A press hides it
//! until the pointer moves to another node. The time comes from `Ui::now`,
//! so tests can use `Ui::set_time`; apps wake up at [`Widgets::wake_at`].

use super::{Anchor, TOOLTIP_DELAY, Widgets, place};
use crate::tree::{ancestors, copy_props, create, root_rect, screen_rect};
use renderfi::{NodeId, Ui, Value, atoms};

#[derive(Default)]
pub(crate) struct Tip {
    /// The hovered node at the last frame.
    hovered: Option<NodeId>,
    /// The node whose tooltip waits or shows.
    owner: Option<NodeId>,
    /// When the pointer came to `owner`.
    since: f64,
    shown: Option<NodeId>,
    placed: bool,
    /// A press hid it: wait until the pointer goes to another node.
    blocked: bool,
}

impl Tip {
    pub(crate) fn wake_at(&self) -> Option<f64> {
        (self.owner.is_some() && self.shown.is_none() && !self.blocked).then_some(self.since + TOOLTIP_DELAY)
    }

    pub(crate) fn hide(&mut self, ui: &mut Ui) {
        if let Some(t) = self.shown.take() {
            let _ = ui.destroy(t);
        }
    }
}

impl Widgets {
    /// A press hides the tooltip.
    pub(crate) fn tooltip_block(&mut self, ui: &mut Ui) {
        self.tip.hide(ui);
        self.tip.blocked = true;
    }

    /// The node with a tooltip at or above `node`.
    fn tip_owner(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        let has = |n: NodeId, prop| matches!(ui.context().get_set(n, prop), Some(Value::String(s)) if !s.is_empty());
        ancestors(ui, node).find(|&n| has(n, self.n.tooltip) || has(n, self.n.tooltip_key))
    }

    /// The tooltip node that shows now, if any.
    pub fn tooltip_node(&self) -> Option<NodeId> {
        self.tip.shown
    }

    pub(crate) fn tooltip_frame(&mut self, ui: &mut Ui) {
        let hovered = ui.hovered();
        if hovered != self.tip.hovered {
            self.tip.hovered = hovered;
            let owner = hovered.and_then(|h| self.tip_owner(ui, h));
            if owner != self.tip.owner {
                self.tip.hide(ui);
                self.tip = Tip { hovered, owner, since: ui.now(), ..Tip::default() };
            }
        }
        let Some(owner) = self.tip.owner else { return };
        if let Some(t) = self.tip.shown {
            if !self.tip.placed
                && let Some(r) = screen_rect(ui, owner)
            {
                self.tip.placed = place(ui, t, Anchor::Below(r)).is_some();
            }
            return;
        }
        let due = ui.now() >= self.tip.since + TOOLTIP_DELAY;
        if !due || self.tip.blocked || self.popup.is_some() || ui.dragging().is_some() {
            return;
        }
        let r = self.show_tooltip(ui, owner);
        debug_assert!(r.is_ok(), "tooltip: {r:?}");
    }

    fn show_tooltip(&mut self, ui: &mut Ui, owner: NodeId) -> Result<(), renderfi::Error> {
        let (root, _) = root_rect(ui).ok_or(renderfi::Error::InvalidHandle)?;
        let r = screen_rect(ui, owner).ok_or(renderfi::Error::InvalidHandle)?;
        let tip = create(ui, Some(root), "tooltip")?;
        let text = ui.add(Some(tip), "text", "")?;
        copy_props(ui, owner, text, &[(self.n.tooltip, atoms::TEXT), (self.n.tooltip_key, atoms::TEXT_KEY)])?;
        crate::tree::place_at(ui, tip, r.x, r.y + r.height)?;
        self.tip.shown = Some(tip);
        Ok(())
    }
}
