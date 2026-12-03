//! Children a native widget placed with a transform and an opacity
//! (`Children::place_with`, `WidgetCx::move_child`): a carousel, a card
//! stack, a cover flow.
//!
//! The values sit on the child's `NodeLayout` (`placing`) and the widget's
//! (`child_space`). Painting, hit testing and `node_to_screen` read them in
//! `FrameState::placement`, the one place every transform of a node comes
//! from, so they all agree. Nothing here styles or lays out a node:
//!
//! - a change bumps `visual_version` (a new display list) and notes the
//!   widget as changed for the kept layer pictures above it;
//! - the pictures of the children stay. While the widget says
//!   `ChildSpace::animating`, each placed child is a kept layer (layers.rs):
//!   it is recorded once and then only moved, and a GPU backend keeps its
//!   texture.
//!
//! A node that no widget placed this way pays one test of an empty field.

use crate::frame::{FrameState, NodeLayout, Placement};
use crate::space3d::ChildOrder;
use crate::native::{ChildSpace, Placing};
use rf_core::transform3d as m3;
use rf_core::{Context, NodeId};
use rf_render::effect as fx;
use std::collections::HashMap;

/// `m` applied around the point (x, y).
fn around(x: f32, y: f32, m: &m3::Mat4) -> m3::Mat4 {
    m3::mul(&m3::translate(x, y, 0.0), &m3::mul(m, &m3::translate(-x, -y, 0.0)))
}

/// The matrix as a 2D transform, when it stays in the plane (a turn around z
/// made of sines and cosines is 2D only up to rounding).
fn flat(m: &m3::Mat4) -> Option<rf_render::Transform> {
    const EPS: f32 = 1e-6;
    let zero = [m[2], m[3], m[6], m[7], m[8], m[9], m[11], m[14]].iter().all(|v| v.abs() <= EPS);
    (zero && (m[10] - 1.0).abs() <= EPS && (m[15] - 1.0).abs() <= EPS).then(|| [m[0], m[1], m[4], m[5], m[12], m[13]])
}

impl FrameState {
    /// The space the widget that placed `id` gave its children.
    fn space_of(&self, ctx: &Context, id: NodeId) -> Option<(NodeId, &NodeLayout, &ChildSpace)> {
        let parent = ctx.node(id)?.parent?;
        let pl = self.layout(parent)?;
        Some((parent, pl, pl.child_space()?))
    }

    /// True while the widget that placed `id` moves its children.
    #[cold]
    pub(crate) fn placed_animating(&self, ctx: &Context, id: NodeId) -> bool {
        self.space_of(ctx, id).is_some_and(|(_, _, s)| s.animating)
    }

    /// `FrameState::placement` for a node placed with a transform: the
    /// widget's matrix around the middle of the box, then the shared
    /// perspective, on top of the node's own CSS transform.
    #[cold]
    pub(crate) fn placement_placed(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<Placement> {
        let p = l.placing()?;
        let (x, y, w, h) = (l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height);
        let mut m = around(x + w / 2.0, y + h / 2.0, &p.matrix);
        let space = self.space_of(ctx, id);
        // (a child that stays in the widget's plane looks the same from any eye)
        if let Some((parent, pl, s)) = space
            && let Some(d) = s.perspective.filter(|d| *d > 0.0)
            && flat(&p.matrix).is_none()
        {
            // the eye, in the coordinates the child is drawn in: the
            // widget's own scroll offset moves the children, not its box
            let sc = if pl.style.paint.clip { scroll.get(&parent).copied().unwrap_or((0.0, 0.0)) } else { (0.0, 0.0) };
            let (ox, oy) = s.origin.unwrap_or((pl.content.width / 2.0, pl.content.height / 2.0));
            m = m3::mul(&around(pl.content.x - off.0 + sc.0 + ox, pl.content.y - off.1 + sc.1 + oy, &m3::perspective(d)), &m);
        }
        let own = l.style.paint.transform.as_deref();
        if let Some(t) = own {
            m = m3::mul(&m, &t.matrix3d(crate::space3d::transform_box(l, t, off)));
        }
        let (animating, shared) = space.map_or((false, false), |(_, _, s)| (s.animating, s.shared));
        let backface_hidden = space.is_some_and(|(_, _, s)| s.backface_hidden) || own.is_some_and(|t| t.backface_hidden);
        match flat(&m) {
            // only moved, and at rest: on the pixel grid, text stays sharp
            Some(t) if !backface_hidden && !animating && t[..4] == [1.0, 0.0, 0.0, 1.0] => Some(Placement::Offset((off.0 - t[4], off.1 - t[5]))),
            Some(t) if !backface_hidden => Some(Placement::Matrix(t)),
            _ => Some(Placement::Space { matrix: m, flatten: !shared, backface_hidden }),
        }
    }

    /// The children of a widget with a `ChildSpace` in paint order, back
    /// to front. `None`: tree order.
    #[cold]
    pub(crate) fn placed_order(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<ChildOrder> {
        let space = l.child_space()?;
        let children = &ctx.node(id)?.children;
        // the children the widget listed come last, in its order
        let listed: Vec<NodeId> = space.order.iter().flatten().filter_map(|&i| children.get(i).copied()).collect();
        let mut rest: Vec<NodeId> = if listed.is_empty() { children.clone() } else { children.iter().copied().filter(|c| !listed.contains(c)).collect() };
        // the others: in one 3D space from back to front, else in tree order
        let mut sorted = None;
        if space.shared && rest.len() > 1 {
            let found = self.depth_order(ctx, scroll, id, &rest, &fx::IDENTITY3D, off);
            rest = found.order.iter().map(|&i| rest[i as usize]).collect();
            sorted = Some(found);
        } else if space.order.is_none() {
            return None;
        }
        let count = if sorted.is_some() { rest.len() } else { 0 };
        rest.extend(listed);
        Some(ChildOrder { order: rest, sorted: count, space: sorted, placed: true })
    }

    /// `WidgetCx::move_child` and `set_child_space`: new transforms and
    /// opacities for placed children of `node`, with no layout.
    pub(crate) fn move_children(&mut self, ctx: &Context, node: NodeId, moves: &[(usize, Placing)], space: Option<ChildSpace>) {
        let children = ctx.node(node).map_or(&[][..], |n| &n.children);
        let mut changed = false;
        for (index, p) in moves {
            let Some(&child) = children.get(*index) else { continue };
            if let Some(l) = self.layout_mut(child).filter(|l| l.placing() != Some(p)) {
                let had = l.placing().is_some();
                l.set_placing(Some(*p));
                changed = true;
                self.child_moved(child);
                // (a node above a lifted node that a widget places now: the
                // chunks of the lists are not tested as one until the next
                // update makes the lists again, see lift.rs)
                if !had {
                    self.lift_moved_by_widget(child);
                }
            }
        }
        if let Some(space) = space
            && let Some(l) = self.layout_mut(node).filter(|l| l.child_space() != Some(&space))
        {
            let had = l.child_space().is_some();
            l.set_child_space(space);
            changed = true;
            if !had {
                self.lift_moved_by_widget(node);
            }
        }
        if changed {
            self.children_moved(ctx, node);
        }
    }
}
