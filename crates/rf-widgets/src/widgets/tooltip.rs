//! Tooltips: a node with a `tooltip` (or `tooltip-key`) property shows that
//! text after the pointer rests on it for [`TOOLTIP_DELAY`] seconds.
//!
//! ```text
//! <button class="tool" tooltip="Move (G)" tooltip-key="tip.move">...</button>
//! ```
//!
//! Unknown attributes are errors in markup, so `tooltip` is a property of
//! the widget types and of `button` (a box with a tooltip). Their `on-hover`
//! tells the widgets when the pointer comes and goes. The tooltip goes
//! under the pointer, or above it when there is no room. A press hides it
//! until the pointer moves to another node. The time comes from `Ui::now`,
//! so tests can use `Ui::set_time`; apps wake up at [`Widgets::wake_at`].

use super::{Anchor, TOOLTIP_DELAY, Widgets, place};
use crate::tree::{ancestors, copy_props, root_rect, var_number};
use renderfi::{NodeId, Rect, Ui, Value, atoms};

/// Distance of the tooltip from the pointer, so the cursor does not hide
/// it. A skin changes it with the variable `--tooltip-gap`.
const POINTER_GAP: f32 = 18.0;

#[derive(Default)]
pub(crate) struct Tip {
    /// The node whose tooltip waits or shows.
    owner: Option<NodeId>,
    /// When the pointer came to `owner`.
    since: f64,
    /// Seconds to wait: `--tooltip-delay` at the owner, else [`TOOLTIP_DELAY`].
    delay: f64,
    shown: Option<NodeId>,
    /// Where the pointer was when the tooltip showed; None once placed.
    place: Option<Anchor>,
    /// A press hid it: wait until the pointer goes to another node.
    blocked: bool,
}

impl Tip {
    pub(crate) fn wake_at(&self) -> Option<f64> {
        (self.owner.is_some() && self.shown.is_none() && !self.blocked).then_some(self.since + self.delay)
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

    /// The node with a tooltip at or above `node` (also the `title` of an
    /// HTML page).
    fn tip_owner(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        let has = |n: NodeId, prop| matches!(ui.context().get_set(n, prop), Some(Value::String(s)) if !s.is_empty());
        let title = ui.context().lookup_atom("title");
        ancestors(ui, node).find(|&n| has(n, self.n.tooltip) || has(n, self.n.tooltip_key) || title.is_some_and(|t| has(n, t)))
    }

    /// The tooltip node that shows now, if any.
    pub fn tooltip_node(&self) -> Option<NodeId> {
        self.tip.shown
    }

    /// The pointer entered or left a node with an `on-hover` for tooltips:
    /// start waiting for the tooltip of the node under the pointer.
    pub(crate) fn tooltip_hover(&mut self, ui: &mut Ui) {
        let owner = ui.hovered().and_then(|h| self.tip_owner(ui, h));
        if owner != self.tip.owner {
            self.tip.hide(ui);
            let delay = owner.map_or(TOOLTIP_DELAY, |o| var_number(ui, o, "--tooltip-delay", TOOLTIP_DELAY));
            self.tip = Tip { owner, since: ui.now(), delay, ..Tip::default() };
        }
    }

    /// Per frame: show the tooltip when it is due, place it once it has a size.
    pub(crate) fn tooltip_frame(&mut self, ui: &mut Ui) {
        let Some(owner) = self.tip.owner else { return };
        if let Some(t) = self.tip.shown {
            if let Some(anchor) = self.tip.place
                && place(ui, t, anchor).is_some()
            {
                self.tip.place = None;
            }
            return;
        }
        let due = ui.now() >= self.tip.since + self.tip.delay;
        if !due || self.tip.blocked || self.popup.is_some() || ui.dragging().is_some() {
            return;
        }
        let Some((x, y)) = ui.pointer() else { return };
        let r = self.show_tooltip(ui, owner, x, y);
        debug_assert!(r.is_ok(), "tooltip: {r:?}");
    }

    fn show_tooltip(&mut self, ui: &mut Ui, owner: NodeId, x: f32, y: f32) -> Result<(), renderfi::Error> {
        let (root, _) = root_rect(ui).ok_or(renderfi::Error::InvalidHandle)?;
        let tip = ui.add(Some(root), "tooltip", "")?;
        let text = ui.add(Some(tip), "text", "")?;
        copy_props(ui, owner, text, &[(self.n.tooltip, atoms::TEXT), (self.n.tooltip_key, atoms::TEXT_KEY)])?;
        // (an HTML title)
        if let Some(t) = ui.context().lookup_atom("title").and_then(|t| ui.context().get_set(owner, t).cloned())
            && ui.context().get_set(owner, self.n.tooltip).is_none()
        {
            ui.set(text, atoms::TEXT, t)?;
        }
        // under the pointer, or above it: the gap on both sides; at the
        // side of an item of a vertical toolbar
        let gap = var_number(ui, owner, "--tooltip-gap", POINTER_GAP as f64) as f32;
        let anchor = match super::toolbar::tip_side(ui, &self.n, owner) {
            Some(r) => Anchor::Side(r),
            None => Anchor::Below(Rect::new(x, y - gap, 0.0, 2.0 * gap)),
        };
        crate::tree::place_at(ui, tip, x, y + gap)?;
        crate::tree::mark_part(ui, text, tip, "text", "text")?; // `tooltip::part(text)`
        self.tip.shown = Some(tip);
        self.tip.place = Some(anchor);
        Ok(())
    }
}
