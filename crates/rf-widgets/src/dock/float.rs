//! Floating groups: a `dock-float` over the dock, at its own place and
//! size, with a split or an area inside (like the dock itself).

use super::Dock;
use crate::tree::{children, closest, is};
use renderfi::{Action, Error, LengthUnit, NodeId, Rect, Ui, Value, atoms};

/// The smallest size of a floating group, in pixels.
const MIN_FLOAT: f32 = 80.0;

impl Dock {
    /// The floating groups, in the order they were made.
    pub fn floats(&self, ui: &Ui) -> Vec<NodeId> {
        children(ui, self.root).iter().copied().filter(|&k| is(ui, k, self.n.float)).collect()
    }

    /// The floating group `node` is in (an area, a panel, anything inside).
    pub fn float_of(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        closest(ui, node, self.n.float).filter(|&f| self.owns(ui, f))
    }

    /// Take `panel` out of its place and show it in a new floating group
    /// at `rect` (pixels from the dock's corner). The group is kept inside
    /// the dock. Returns the `dock-float` node.
    pub fn float_panel(&mut self, ui: &mut Ui, panel: NodeId, rect: Rect) -> Result<NodeId, Error> {
        if !is(ui, panel, self.n.panel) {
            return Err(Error::InvalidArgument("float_panel takes a dock-panel"));
        }
        let from = self.place(ui, panel);
        self.restore_maximized(ui)?;
        let float = self.new_float(ui, rect)?;
        let area = self.new_area(ui)?;
        ui.append_child(float, area)?;
        ui.append_child(area, panel)?;
        self.panel_left(ui, from)?;
        self.sync_tabs(ui, area)?;
        self.activate(ui, panel)?;
        Ok(float)
    }

    /// Where a floating group is and how large: pixels from the dock's corner.
    pub fn float_rect(&self, ui: &Ui, float: NodeId) -> Rect {
        let px = |prop| match ui.get(float, prop) {
            Ok(Value::Length(l)) if l.unit == LengthUnit::Px => l.value,
            Ok(v) => v.as_f32().unwrap_or(0.0),
            Err(_) => 0.0,
        };
        Rect::new(px(atoms::LEFT), px(atoms::TOP), px(atoms::WIDTH), px(atoms::HEIGHT))
    }

    /// Move and size a floating group. It is kept inside the dock (when
    /// the dock has a size yet).
    pub fn set_float_rect(&self, ui: &mut Ui, float: NodeId, rect: Rect) -> Result<(), Error> {
        if !is(ui, float, self.n.float) {
            return Err(Error::InvalidArgument("set_float_rect takes a dock-float"));
        }
        let r = self.keep_inside(ui, rect);
        for (prop, v) in [(atoms::LEFT, r.x), (atoms::TOP, r.y), (atoms::WIDTH, r.width), (atoms::HEIGHT, r.height)] {
            ui.set(float, prop, v.round())?;
        }
        Ok(())
    }

    /// A new, empty floating group at `rect`, over the other groups.
    pub(super) fn new_float(&self, ui: &mut Ui, rect: Rect) -> Result<NodeId, Error> {
        let float = ui.add(None, "dock-float", "")?;
        ui.append_child(self.root, float)?;
        self.set_float_rect(ui, float, rect)?;
        Ok(float)
    }

    /// `rect` at least `MIN_FLOAT` large, and moved into the dock.
    fn keep_inside(&self, ui: &Ui, rect: Rect) -> Rect {
        let (w, h) = (rect.width.max(MIN_FLOAT), rect.height.max(MIN_FLOAT));
        let Some(dock) = ui.layout(self.root).map(|l| l.rect).filter(|r| r.width > 0.0 && r.height > 0.0) else {
            return Rect::new(rect.x, rect.y, w, h);
        };
        let (w, h) = (w.min(dock.width), h.min(dock.height));
        Rect::new(rect.x.clamp(0.0, dock.width - w), rect.y.clamp(0.0, dock.height - h), w, h)
    }

    // ---- moving a group ----------------------------------------------------

    pub(super) fn float_drag_start(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(float) = self.float_of(ui, a.node) else { return Ok(()) };
        let r = self.float_rect(ui, float);
        self.moving = Some((float, (r.x, r.y)));
        // the group that moves comes to the front
        ui.append_child(self.root, float)
    }

    pub(super) fn float_drag_move(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some((float, (x, y))) = self.moving else { return Ok(()) };
        let r = self.float_rect(ui, float);
        self.set_float_rect(ui, float, Rect::new(x + a.dx, y + a.dy, r.width, r.height))
    }

    /// A tab dropped with Shift held: float its panel at the pointer, at
    /// the size of the area it came from (at most 480 x 360).
    pub(super) fn float_at_pointer(&mut self, ui: &mut Ui, panel: NodeId, a: &Action) -> Result<(), Error> {
        let (ox, oy) = ui.layout(self.root).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
        let size = self.area_of(ui, panel).and_then(|area| ui.layout(area)).map_or((320.0, 240.0), |l| (l.rect.width.min(480.0), l.rect.height.min(360.0)));
        self.float_panel(ui, panel, Rect::new(a.x - ox - 20.0, a.y - oy - 10.0, size.0, size.1)).map(|_| ())
    }
}
