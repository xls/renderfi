//! Dragging: a tab to move its panel, a handle to resize two neighbours.

use super::{Dock, Zone, flex};
use crate::tree::{children, closest, parent};
use renderfi::{Action, Error, NodeId, Ui, Value, atoms};

/// A tab being dragged.
#[derive(Clone, Copy)]
pub(super) struct TabDrag {
    panel: NodeId,
    /// Follows the pointer.
    ghost: NodeId,
    /// Shows where the panel would land.
    marker: NodeId,
    target: Option<(NodeId, Zone)>,
    /// Distance of the ghost from the pointer.
    offset: f32,
}

/// A handle being dragged: the neighbours and what they had at the start.
#[derive(Clone, Copy)]
pub(super) struct Resize {
    nodes: [NodeId; 2],
    column: bool,
    pixels: [f32; 2],
    grow: [f32; 2],
}

/// The ghost and the marker lie over the dock and never take the pointer.
const OVERLAY: &str = "position: absolute; pointer-events: none";

/// Distance of the ghost from the pointer. A skin changes it with the
/// variable `--rf-dock-ghost-offset`.
const GHOST_OFFSET: f32 = 12.0;

impl Dock {
    // ---- tabs -------------------------------------------------------------

    pub(super) fn tab_drag_start(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(panel) = self.panel_of_tab(ui, a.node) else { return Ok(()) };
        let overlay = |ui: &mut Ui, class: &str| -> Result<NodeId, Error> {
            let node = ui.add(Some(self.root), "box", OVERLAY)?;
            ui.set(node, atoms::CLASS, class)?;
            Ok(node)
        };
        let marker = overlay(ui, "dock-drop")?;
        ui.set(marker, atoms::DISPLAY, atoms::NONE)?;
        let ghost = overlay(ui, "dock-ghost")?;
        self.title_text(ui, ghost, panel)?;
        let offset = crate::tree::var_number(ui, self.root, "--rf-dock-ghost-offset", GHOST_OFFSET as f64) as f32;
        self.drag = Some(TabDrag { panel, ghost, marker, target: None, offset });
        self.tab_drag_move(ui, a)
    }

    pub(super) fn tab_drag_move(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(mut drag) = self.drag else { return Ok(()) };
        // absolute nodes are placed from the dock's corner
        let (ox, oy) = ui.layout(self.root).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
        ui.set(drag.ghost, atoms::LEFT, a.x - ox + drag.offset)?;
        ui.set(drag.ghost, atoms::TOP, a.y - oy + drag.offset)?;
        let target = self.drop_target(ui, drag.panel, a);
        if target != drag.target {
            drag.target = target;
            self.drag = Some(drag);
            match target.and_then(|(area, zone)| Some(zone.rect(ui.layout(area)?.rect))) {
                Some(r) => {
                    for (prop, v) in [(atoms::LEFT, r.x - ox), (atoms::TOP, r.y - oy), (atoms::WIDTH, r.width), (atoms::HEIGHT, r.height)] {
                        ui.set(drag.marker, prop, v)?;
                    }
                    ui.set(drag.marker, atoms::DISPLAY, Value::Null)?;
                }
                None => ui.set(drag.marker, atoms::DISPLAY, atoms::NONE)?,
            }
        }
        Ok(())
    }

    pub(super) fn tab_drop(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(drag) = self.drag else { return Ok(()) };
        let target = self.drop_target(ui, drag.panel, a);
        self.cancel_drag(ui)?;
        if a.mods.shift {
            // a drop with Shift held: the panel floats there
            return self.float_at_pointer(ui, drag.panel, a);
        }
        match target {
            Some((area, zone)) => self.move_panel(ui, drag.panel, area, zone),
            None => Ok(()), // dropped outside of every area
        }
    }

    /// Stop a running tab drag without moving anything.
    pub(super) fn cancel_drag(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(drag) = self.drag.take() else { return Ok(()) };
        ui.destroy(drag.ghost)?;
        ui.destroy(drag.marker)
    }

    /// Where `panel` would land if dropped now. None: nowhere, or a place
    /// that would change nothing.
    fn drop_target(&self, ui: &Ui, panel: NodeId, a: &Action) -> Option<(NodeId, Zone)> {
        let area = self.area_of(ui, a.target)?;
        // on the tab strip a drop always adds a tab
        let zone = match closest(ui, a.target, self.n.tabs) {
            Some(_) => Zone::Center,
            None => Zone::at(ui.layout(area)?.rect, a.x, a.y),
        };
        let own = parent(ui, panel) == Some(area);
        (!(own && (zone == Zone::Center || self.panels(ui, area).len() == 1))).then_some((area, zone))
    }

    // ---- handles ----------------------------------------------------------

    pub(super) fn resize_start(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let split = parent(ui, a.node).ok_or(Error::InvalidHandle { node: a.node })?;
        let kids = children(ui, split);
        let i = kids.iter().position(|&k| k == a.node).ok_or(Error::NO_NODE)?;
        let nodes = [kids[i - 1], kids[i + 1]];
        // sizes must be final and must follow the pointer without a transition
        self.frame(ui);
        for n in nodes {
            ui.remove_class(n, "dock-enter")?;
        }
        let column = self.is_column(ui, split);
        let pixels = nodes.map(|n| ui.layout(n).map_or(0.0, |l| if column { l.rect.height } else { l.rect.width }));
        self.resize = Some(Resize { nodes, column, pixels, grow: nodes.map(|n| flex(ui, n).0) });
        self.resize_move(ui, a)
    }

    pub(super) fn resize_move(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(r) = self.resize else { return Ok(()) };
        let room = |pixels: f32| (pixels - self.min_size).max(0.0);
        let d = (if r.column { a.dy } else { a.dx }).clamp(-room(r.pixels[0]), room(r.pixels[1])).round();
        let pixels = [r.pixels[0] + d, r.pixels[1] - d];
        let both_flexible = r.grow[0] > 0.0 && r.grow[1] > 0.0;
        for i in 0..2 {
            if r.grow[i] == 0.0 {
                // a fixed size follows the pointer in pixels
                ui.set(r.nodes[i], atoms::FLEX_BASIS, pixels[i])?;
            } else if both_flexible {
                // two flexible neighbours split their weight like their pixels
                // (never 0: that would mean a fixed size)
                let weight = ((r.grow[0] + r.grow[1]) * pixels[i] / (pixels[0] + pixels[1]).max(1.0)).max(0.001);
                ui.set(r.nodes[i], atoms::FLEX_GROW, weight)?;
            }
            // a flexible neighbour of a fixed one just takes what is left
        }
        Ok(())
    }
}
