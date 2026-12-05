//! Changing the dock tree: moving panels, removing empty areas, maximizing.

use super::{Dock, FLEXIBLE, Flex, flex, set_flex};
use crate::tree::{children, is, parent, replace};
use renderfi::{Error, NodeId, Rect, Ui, Value, atoms};

/// Where a panel lands in a target area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    /// A new area left of the target; the target keeps the other half.
    Left,
    Right,
    Top,
    Bottom,
    /// A new tab in the target area.
    Center,
}

/// A maximized area, and what to undo to get the normal layout back.
pub(super) struct Maximized {
    pub(super) area: NodeId,
    /// Nodes hidden with `display: none`.
    hidden: Vec<NodeId>,
    /// The normal sizes of the area and the splits above it.
    pub(super) sizes: Vec<(NodeId, Flex)>,
}

impl Zone {
    /// The zone under the pointer: an edge when the pointer is in the outer
    /// quarter of `area`, else the center.
    pub(super) fn at(area: Rect, x: f32, y: f32) -> Zone {
        let (fx, fy) = ((x - area.x) / area.width.max(1.0), (y - area.y) / area.height.max(1.0));
        let edges = [(fx, Zone::Left), (1.0 - fx, Zone::Right), (fy, Zone::Top), (1.0 - fy, Zone::Bottom)];
        let (distance, zone) = edges.into_iter().fold((f32::MAX, Zone::Center), |best, e| if e.0 < best.0 { e } else { best });
        if distance < 0.25 { zone } else { Zone::Center }
    }

    /// The part of `area` a panel dropped on this zone will cover.
    pub(super) fn rect(self, area: Rect) -> Rect {
        let (w, h) = (area.width / 2.0, area.height / 2.0);
        match self {
            Zone::Left => Rect::new(area.x, area.y, w, area.height),
            Zone::Right => Rect::new(area.x + w, area.y, w, area.height),
            Zone::Top => Rect::new(area.x, area.y, area.width, h),
            Zone::Bottom => Rect::new(area.x, area.y + h, area.width, h),
            Zone::Center => area,
        }
    }

    fn is_column(self) -> bool {
        matches!(self, Zone::Top | Zone::Bottom)
    }
}

impl Dock {
    /// Move `panel` to the area `target`: as a new tab ([`Zone::Center`]) or
    /// into a new area on one side of it. The panel node is moved, not
    /// rebuilt. An area left empty is removed. `panel` can also be a new
    /// `dock-panel` node that is not in the dock yet.
    pub fn move_panel(&mut self, ui: &mut Ui, panel: NodeId, target: NodeId, zone: Zone) -> Result<(), Error> {
        if !is(ui, panel, self.n.panel) || !is(ui, target, self.n.area) || !self.owns(ui, target) {
            return Err(Error::InvalidArgument("move_panel takes a dock-panel and a dock-area of this dock"));
        }
        let from = self.place(ui, panel);
        if from.map(|(area, _)| area) == Some(target) && (zone == Zone::Center || self.panels(ui, target).len() == 1) {
            // nothing would move
            return self.activate(ui, panel);
        }
        self.restore_maximized(ui)?;
        let dest = match zone {
            Zone::Center => target,
            _ => {
                let area = self.new_area(ui)?;
                self.insert_beside(ui, target, area, zone)?;
                area
            }
        };
        ui.append_child(dest, panel)?;
        self.panel_left(ui, from)?;
        self.sync_tabs(ui, dest)?;
        self.activate(ui, panel)
    }

    /// Take `panel` out of the dock. The node stays alive and detached: the
    /// caller destroys it or adds it again later with [`Dock::move_panel`].
    pub fn remove_panel(&mut self, ui: &mut Ui, panel: NodeId) -> Result<(), Error> {
        let from = self.place(ui, panel);
        if from.is_none() {
            return Err(Error::InvalidArgument("remove_panel takes a panel of this dock"));
        }
        self.restore_maximized(ui)?;
        ui.context_mut().detach(panel)?;
        self.panel_left(ui, from)
    }

    /// The area of `panel` and its tab index, if it is in this dock.
    pub(super) fn place(&self, ui: &Ui, panel: NodeId) -> Option<(NodeId, usize)> {
        let area = parent(ui, panel).filter(|&a| is(ui, a, self.n.area) && self.owns(ui, a))?;
        Some((area, self.panels(ui, area).iter().position(|&p| p == panel)?))
    }

    /// A panel left the area and tab index `from`: fix the tabs, or remove the area if it is empty.
    pub(super) fn panel_left(&mut self, ui: &mut Ui, from: Option<(NodeId, usize)>) -> Result<(), Error> {
        let Some((area, index)) = from else { return Ok(()) };
        if self.panels(ui, area).is_empty() {
            return self.remove_item(ui, area);
        }
        // keep showing the same panel when a tab before it left
        let active = self.active_index(ui, area);
        if index < active {
            ui.set(area, self.n.active, active as i64 - 1)?;
        }
        self.sync_tabs(ui, area)
    }

    /// Put the area `new` on the `zone` side of `target`.
    fn insert_beside(&mut self, ui: &mut Ui, target: NodeId, new: NodeId, zone: Zone) -> Result<(), Error> {
        let column = zone.is_column();
        let before = matches!(zone, Zone::Left | Zone::Top);
        let size = self.final_flex(ui, target);
        let split = parent(ui, target).ok_or(Error::InvalidHandle { node: target })?;
        if is(ui, split, self.n.split) && self.is_column(ui, split) == column {
            // the split already runs this way: the new area takes half of the target's share
            let handle = self.new_handle(ui, column)?;
            let at = children(ui, split).iter().position(|&k| k == target).ok_or(Error::NO_NODE)? + usize::from(!before);
            for (i, node) in (if before { [new, handle] } else { [handle, new] }).into_iter().enumerate() {
                ui.insert_child(split, at + i, node)?;
            }
            let half = (size.0 / 2.0, size.1 / 2.0);
            self.size_to(ui, target, None, half)?;
            self.size_to(ui, new, Some((0.0, 0.0)), half)
        } else {
            // a new split takes the target's place and holds both
            let inner = self.new_split(ui, column)?;
            set_flex(ui, inner, size)?;
            replace(ui, target, inner)?;
            self.entering.retain(|(n, _)| *n != target);
            set_flex(ui, target, FLEXIBLE)?;
            self.link_split(ui, inner, &if before { [new, target] } else { [target, new] })?;
            self.size_to(ui, new, Some((0.0, 0.0)), FLEXIBLE)
        }
    }

    /// Give `node` the size `to`. With the `dock-animate` class on the dock
    /// the size is set by the next [`Dock::frame`], so that a CSS transition
    /// on `.dock-enter` runs from `from` (or from the size it has now).
    fn size_to(&mut self, ui: &mut Ui, node: NodeId, from: Option<Flex>, to: Flex) -> Result<(), Error> {
        if !ui.has_class(self.root, "dock-animate") {
            return set_flex(ui, node, to);
        }
        if let Some(from) = from {
            set_flex(ui, node, from)?;
            // (it starts at `from` at once: as in CSS, the transition that
            // `dock-enter` adds would else run from the size it had)
            ui.finish_transitions(node);
        }
        ui.add_class(node, "dock-enter")?;
        self.entering.retain(|(n, _)| *n != node);
        self.entering.push((node, to));
        Ok(())
    }

    /// Set the size of `node`, or the size it animates to if it is still animating in.
    fn set_final(&mut self, ui: &mut Ui, node: NodeId, size: Flex) -> Result<(), Error> {
        match self.entering.iter_mut().find(|(n, _)| *n == node) {
            Some(entry) => {
                entry.1 = size;
                Ok(())
            }
            None => set_flex(ui, node, size),
        }
    }

    /// Remove an empty area. A split left with one child is replaced by that child.
    fn remove_item(&mut self, ui: &mut Ui, item: NodeId) -> Result<(), Error> {
        if let Some(float) = parent(ui, item).filter(|&p| is(ui, p, self.n.float)) {
            // a floating group with nothing left goes away
            self.entering.retain(|(n, _)| *n != item);
            return ui.destroy(float);
        }
        let Some(split) = parent(ui, item).filter(|&p| is(ui, p, self.n.split)) else {
            // the last area of the dock stays, empty
            return self.sync_tabs(ui, item);
        };
        let kids = children(ui, split);
        let i = kids.iter().position(|&k| k == item).ok_or(Error::NO_NODE)?;
        let handle = kids[if i == 0 { 1 } else { i - 1 }];
        ui.destroy(handle)?;
        ui.destroy(item)?;
        self.entering.retain(|(n, _)| *n != item);
        let &[only] = children(ui, split) else { return self.keep_filled(ui, split) };
        let size = self.final_flex(ui, split);
        self.set_final(ui, only, size)?;
        replace(ui, split, only)?;
        ui.destroy(split)?;
        match parent(ui, only).filter(|&up| is(ui, up, self.n.split)) {
            Some(up) if is(ui, only, self.n.split) && self.is_column(ui, up) == self.is_column(ui, only) => self.dissolve(ui, only, up),
            Some(up) => self.keep_filled(ui, up),
            None => Ok(()),
        }
    }

    /// `inner` is a split inside the split `outer` and runs the same way:
    /// move its children into `outer` and remove it. The flexible children
    /// share the size `inner` had (in pixels if that size was fixed).
    fn dissolve(&mut self, ui: &mut Ui, inner: NodeId, outer: NodeId) -> Result<(), Error> {
        let (grow, basis) = self.final_flex(ui, inner);
        // per child: the weight it has now and the one it animates to
        let items: Vec<(NodeId, f32, f32)> = self.items(ui, inner).map(|item| (item, flex(ui, item).0, self.final_flex(ui, item).0)).collect();
        let total = |weight: fn(&(NodeId, f32, f32)) -> f32| items.iter().map(weight).sum::<f32>().max(f32::MIN_POSITIVE);
        let (total_now, total_final) = (total(|i| i.1), total(|i| i.2));
        let fixed: f32 = items.iter().filter(|i| i.2 == 0.0).map(|i| flex(ui, i.0).1).sum();
        let share = |part: f32| if grow > 0.0 { (grow * part, 0.0) } else { (0.0, (basis - fixed).max(0.0) * part) };
        for &(item, now, end) in items.iter().filter(|i| i.2 > 0.0) {
            self.size_to(ui, item, Some(share(now / total_now)), share(end / total_final))?;
        }
        // the children take the place of `inner`, which is then empty
        let moved = children(ui, inner).to_vec();
        let at = children(ui, outer).iter().position(|&k| k == inner).ok_or(Error::NO_NODE)?;
        for (i, &node) in moved.iter().enumerate() {
            ui.insert_child(outer, at + i, node)?;
        }
        ui.destroy(inner)?;
        self.keep_filled(ui, outer)
    }

    /// Make sure the children of `split` fill it. Flex only hands out all
    /// free space when the weights add up to 1 or more, so smaller weights
    /// are scaled up. If every child has a fixed size, the largest becomes
    /// flexible.
    pub(super) fn keep_filled(&mut self, ui: &mut Ui, split: NodeId) -> Result<(), Error> {
        if !is(ui, split, self.n.split) {
            return Ok(());
        }
        let sizes: Vec<(NodeId, Flex)> = self.items(ui, split).map(|item| (item, self.final_flex(ui, item))).collect();
        let weights: f32 = sizes.iter().map(|(_, size)| size.0).sum();
        if weights >= 1.0 {
            return Ok(());
        }
        if weights == 0.0 {
            return match sizes.iter().max_by(|a, b| a.1.1.total_cmp(&b.1.1)) {
                Some(&(largest, _)) => self.set_final(ui, largest, FLEXIBLE),
                None => Ok(()),
            };
        }
        sizes.iter().filter(|(_, size)| size.0 > 0.0).try_for_each(|&(item, size)| self.set_final(ui, item, (size.0 / weights, 0.0)))
    }

    // ---- maximize ---------------------------------------------------------

    /// Let `area` fill the whole dock, or go back to the normal layout if an
    /// area is maximized. Nothing is moved: the other areas are only hidden.
    pub fn toggle_maximize(&mut self, ui: &mut Ui, area: NodeId) -> Result<(), Error> {
        if self.maximized.is_some() {
            return self.restore_maximized(ui);
        }
        if !is(ui, area, self.n.area) || !self.owns(ui, area) {
            return Err(Error::InvalidArgument("toggle_maximize takes a dock-area of this dock"));
        }
        if self.float_of(ui, area).is_some() {
            return Ok(()); // a floating group has its own size
        }
        // hide the siblings of the area and of every split above it,
        // and let what is left fill its parent
        let mut max = Maximized { area, hidden: Vec::new(), sizes: Vec::new() };
        let mut node = area;
        while let Some(split) = parent(ui, node).filter(|&p| p != self.root) {
            max.hidden.extend(children(ui, split).iter().copied().filter(|&k| k != node && !is(ui, k, self.n.float)));
            max.sizes.push((node, self.final_flex(ui, node)));
            node = split;
        }
        self.frame(ui);
        for &h in &max.hidden {
            ui.set(h, atoms::DISPLAY, atoms::NONE)?;
        }
        for &(n, _) in &max.sizes {
            set_flex(ui, n, FLEXIBLE)?;
        }
        ui.add_class(area, "maximized")?;
        self.maximized = Some(max);
        Ok(())
    }

    /// Maximize or restore the area under the pointer (for a key like Ctrl+Space).
    pub fn toggle_maximize_hovered(&mut self, ui: &mut Ui) -> Result<(), Error> {
        match ui.hovered().and_then(|n| self.area_of(ui, n)).or(self.maximized()) {
            Some(area) => self.toggle_maximize(ui, area),
            None => Ok(()),
        }
    }

    pub(super) fn restore_maximized(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(max) = self.maximized.take() else { return Ok(()) };
        for h in max.hidden {
            ui.set(h, atoms::DISPLAY, Value::Null)?;
        }
        for (n, size) in max.sizes {
            set_flex(ui, n, size)?;
        }
        ui.remove_class(max.area, "maximized")
    }
}
