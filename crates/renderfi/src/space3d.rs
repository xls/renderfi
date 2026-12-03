//! CSS 3D transforms in paint, hit testing and `node_to_screen`.
//!
//! A node whose transform is 2D never comes here: it takes the fast path
//! in `FrameState::placement`. A node with a 3D function, with
//! `transform-style: preserve-3d` or with `backface-visibility: hidden`,
//! and a transformed child of a `preserve-3d` node, is placed with a 4x4
//! matrix ([`Placement::Space`]).
//!
//! - `perspective` of the parent is part of the child's matrix: the
//!   parent's perspective matrix times the child's own matrix.
//! - `transform-style: flat` (the default): what is inside the node is
//!   flattened into its plane (`flatten` of the push).
//! - `preserve-3d`: the children stay in the node's 3D space. Their
//!   matrices multiply the node's 4x4 without flattening it, and the
//!   children are painted from back to front, sorted by the depth of the
//!   middle of each box ([`FrameState::depth_order`]). Children whose
//!   planes cross are drawn in parts, so each one is in front where it is
//!   nearer to the eye (`rf_render::bsp`). The pointer goes to the child
//!   that is nearest to the eye under it.
//! - A `preserve-3d` node is flat all the same when it clips
//!   (`overflow`), fades (`opacity`), or has an effect (`filter`,
//!   `mix-blend-mode`, `mask-image`, `clip-path`, `will-change`), as in CSS
//!   ([`shares`]).

use crate::frame::{FrameState, NodeLayout, Placement};
use rf_core::transform3d as m3;
use rf_core::{Context, NodeId};
use rf_render::bsp::{self, Quad};
use rf_render::effect::{self as fx, Homography};
use rf_render::{Matrix3d, Transform};
use std::collections::HashMap;
use std::sync::Arc;

/// The paint order of the children of one 3D space
/// ([`FrameState::depth_order`]). The numbers are indices into the list
/// of children that was sorted.
pub(crate) struct SpaceOrder {
    /// Each child once, from back to front.
    pub order: Vec<u32>,
    /// Some children are drawn in parts: every part from back to front,
    /// with the lines that cut it out of its child (`Cmd::PushTransform3d`,
    /// in the coordinates of the parent). `None` nearly always.
    pub parts: Option<Vec<(u32, Option<Box<fx::Cut>>)>>,
    /// Some children cross.
    pub crossing: bool,
}

/// The order of one 3D space as it is kept: the node, the planes of its
/// children and their order.
pub(crate) type KeptOrder = (NodeId, Vec<Quad>, Arc<SpaceOrder>);

/// The children of a node in paint order, when that is not the tree's.
pub(crate) struct ChildOrder {
    /// Each child once, from back to front.
    pub order: Vec<NodeId>,
    /// This many children, the first ones of `order`, share a 3D space:
    /// `space` has their order.
    pub sorted: usize,
    pub space: Option<Arc<SpaceOrder>>,
    /// The space is the one of a widget that placed the children
    /// (placing.rs): its coordinates are the widget's own.
    pub placed: bool,
}

impl ChildOrder {
    /// The children are drawn in parts: the parts from back to front, the
    /// child of each as an index into `order`.
    pub(crate) fn parts(&self) -> Option<impl Iterator<Item = (usize, Option<&fx::Cut>)>> {
        let space = self.space.as_deref()?;
        let parts = space.parts.as_ref()?;
        // (`order` starts with the sorted children in the order of `space.order`)
        Some(parts.iter().map(|(child, cut)| (space.order.iter().position(|c| c == child).unwrap_or(0), cut.as_deref())))
    }

    /// Some of the children that share the 3D space cross.
    pub(crate) fn crossing(&self) -> bool {
        self.space.as_deref().is_some_and(|s| s.crossing)
    }
}

/// The 3D space a `preserve-3d` node gives its children.
#[derive(Clone, Copy)]
pub(crate) struct Space {
    /// The node's coordinates to the coordinates of `base`, not flattened.
    pub matrix: Matrix3d,
    /// Hit testing: the point in the coordinates around the node that
    /// starts the space. `node_to_screen`: unused.
    pub point: (f32, f32),
}

/// True when the children of the node stay in its 3D space
/// (`transform-style: preserve-3d`, and nothing that makes it flat).
pub(crate) fn shares(l: &NodeLayout) -> bool {
    shares_style(&l.style.paint) && l.clip().is_none()
}

/// What of [`shares`] the style says.
pub(crate) fn shares_style(p: &rf_core::style::PaintStyle) -> bool {
    // (`will-change` is a hint: it does not flatten)
    p.transform.as_ref().is_some_and(|t| t.preserve_3d) && !p.clip && p.opacity >= 1.0 && p.effects.as_deref().is_none_or(|e| e.only_hint())
}

/// The node's `perspective` and `perspective-origin`, which are in the
/// matrices of its children. `None`: no perspective.
#[inline]
pub(crate) fn eye(p: &rf_core::style::PaintStyle) -> Option<(f32, &rf_core::style::TransformOrigin)> {
    p.transform.as_ref().filter(|t| t.perspective > 0.0).map(|t| (t.perspective, &t.perspective_origin))
}

/// The matrix of a child in `space`, or on its own when it is flattened.
pub(crate) fn total(space: Option<&Space>, matrix: &Matrix3d, flatten: bool) -> Matrix3d {
    match space {
        Some(s) if !flatten => m3::mul(&s.matrix, matrix),
        _ => *matrix,
    }
}

impl FrameState {
    /// The node's transform, given the offset `off` of its box (scrolling
    /// and moves above it). `None`: no transform.
    #[inline]
    pub(crate) fn placement(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<Placement> {
        let base = self.placement_own(ctx, scroll, id, l, off);
        // motion values move it on top (motion.rs)
        if self.poses.is_empty() {
            return base;
        }
        match self.poses.get(&id) {
            None => base,
            Some(p) => Some(posed(p, l, off, base)),
        }
    }

    /// `placement` without the pose of motion values.
    #[inline]
    fn placement_own(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<Placement> {
        // a native widget placed it with a transform (placing.rs)
        if l.placing().is_some() {
            return self.placement_placed(ctx, scroll, id, l, off);
        }
        let t = l.style.paint.transform.as_deref()?;
        // (`spaces`: some node is `preserve-3d`, so a parent may be)
        if t.preserve_3d || t.backface_hidden || self.spaces || t.is_3d() {
            return self.placement_3d(ctx, scroll, id, l, off);
        }
        Some(placement_2d(l, off))
    }

    /// `placement` for a node that may need a 4x4 matrix.
    #[cold]
    fn placement_3d(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<Placement> {
        let t = l.style.paint.transform.as_deref()?;
        // (a parent without a box, `display: contents`, a span or an
        // anonymous text, is passed: its children are in the space of the
        // box around it)
        let parent = self.space_parent(ctx, id).and_then(|p| self.layout(p).map(|pl| (p, pl)));
        let (mut perspective, mut shared) = (None, false);
        if let Some((p, pl)) = parent
            && let Some(pt) = pl.style.paint.transform.as_deref()
        {
            shared = shares(pl);
            // the parent's box in this node's coordinates: its own scroll
            // offset moves the children, not the box
            let s = if pl.style.paint.clip { scroll.get(&p).copied().unwrap_or((0.0, 0.0)) } else { (0.0, 0.0) };
            perspective = pt.perspective_matrix([pl.rect.x - off.0 + s.0, pl.rect.y - off.1 + s.1, pl.rect.width, pl.rect.height]);
        }
        let moved = t.moves();
        if !(t.is_3d() || t.preserve_3d || ((shared || t.backface_hidden) && moved) || (shared && t.backface_hidden)) {
            return Some(placement_2d(l, off));
        }
        let own = t.matrix3d(transform_box(l, t, off));
        let matrix = perspective.map_or(own, |p| m3::mul(&p, &own));
        Some(Placement::Space { matrix, flatten: !shared, backface_hidden: t.backface_hidden })
    }

    /// The plane of the child `c` of a node with a 3D space: its matrix
    /// in the space and its box. `space` is the node's matrix in the space
    /// and `off` the offset of the children.
    fn child_plane(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, c: NodeId, space: &Matrix3d, off: (f32, f32)) -> Quad {
        let Some(l) = self.layout(c) else { return Quad { matrix: *space, rect: [0.0; 4] } };
        let matrix = match self.placement(ctx, scroll, c, l, off) {
            Some(Placement::Space { matrix, flatten: false, .. }) => m3::mul(space, &matrix),
            // a flat picture in the node's plane
            _ => *space,
        };
        // a child that is not drawn (its widget placed it with opacity 0)
        // has no box here: it crosses nothing
        if l.placing().is_some_and(|p| p.opacity <= 0.0) {
            return Quad { matrix, rect: [0.0; 4] };
        }
        Quad { matrix, rect: [l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height] }
    }

    /// The paint order of `children`, nodes that share the 3D space of
    /// their parent `id`: from back to front by the depth of the middle of
    /// each box. Children at the same depth keep their order. Children
    /// that cross are drawn in parts (`rf_render::bsp`). `space` is the
    /// parent's matrix in the 3D space and `off` the offset of the
    /// children.
    ///
    /// The result is kept for the node while the planes stay the same: a
    /// new display list or a hit test then costs one comparison per child.
    #[cold]
    pub(crate) fn depth_order(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, children: &[NodeId], space: &Matrix3d, off: (f32, f32)) -> Arc<SpaceOrder> {
        let quads: Vec<Quad> = children.iter().map(|&c| self.child_plane(ctx, scroll, c, space, off)).collect();
        let mut kept = self.space_orders.borrow_mut();
        if let Some(at) = kept.iter().position(|k| k.0 == id) {
            if kept[at].1 == quads {
                return kept[at].2.clone();
            }
            kept.remove(at);
        }
        let found = bsp::paint_order(&quads, fx::MAX_CUT);
        // each child once, where its first part is
        let mut order: Vec<u32> = Vec::with_capacity(quads.len());
        for p in &found.parts {
            if p.cut.is_none() || !order.contains(&p.plane) {
                order.push(p.plane);
            }
        }
        // The lines are in the coordinates of the space on screen. A part
        // is drawn inside the parent's own transform: its coordinates.
        let h = fx::homography(space);
        let parts = (found.parts.len() > quads.len()).then(|| {
            let local = |cut: Box<fx::Cut>| Box::new(cut.map(|l| if l == fx::NO_CUT { l } else { fx::pull_line(&h, &l) }));
            found.parts.into_iter().map(|p| (p.plane, p.cut.map(local))).collect()
        });
        let order = Arc::new(SpaceOrder { order, parts, crossing: found.crossing });
        // (a few spaces at most are on screen)
        if kept.len() >= 32 {
            kept.remove(0);
        }
        kept.push((id, quads, order.clone()));
        order
    }

    /// How near to the eye the plane of the child `c` is under the point
    /// (x, y) of the 3D space (`child_plane`): more is nearer. `f32::MIN`
    /// when the plane is not under the point.
    pub(crate) fn depth_under(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, c: NodeId, space: &Matrix3d, off: (f32, f32), (x, y): (f32, f32)) -> f32 {
        let plane = self.child_plane(ctx, scroll, c, space, off);
        bsp::depth_under(&plane.matrix, x, y).map_or(f32::MIN, |(depth, _)| depth)
    }

    /// Layout coordinates of `node` to the window, as a 3x3 matrix of the
    /// node's plane: exact also under 3D transforms and perspective.
    pub(crate) fn node_homography(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId) -> Homography {
        let mut chain = vec![node];
        while let Some(p) = ctx.node(*chain.last().unwrap()).and_then(|n| n.parent) {
            chain.push(p);
        }
        // boxes are drawn at their layout place minus `off`, through `turns`
        let mut off = (0.0, 0.0);
        let mut turns = fx::homography_from_2d(&rf_render::IDENTITY);
        // the 3D space of the node above, and the matrix around that space
        let mut space: Option<(Space, Homography)> = None;
        // (a box that does not clip the node does not scroll it: gap 560)
        let skips = self.clip_skips(ctx, node);
        for &id in chain.iter().rev() {
            let Some(l) = self.layout(id) else { continue };
            // as the display list draws them (and `to_screen` places them):
            // a fixed node from the window's corner, whatever is above it,
            // and a sticky node moved by its stick
            if self.is_fixed(id) {
                (off, turns, space) = ((0.0, 0.0), fx::homography_from_2d(&rf_render::IDENTITY), None);
            }
            if self.is_sticky(id) {
                off = self.sticky_off(ctx, scroll, id, l, off);
            }
            let mut inner = None;
            match self.placement(ctx, scroll, id, l, off) {
                None => {}
                Some(Placement::Offset(moved)) => off = moved,
                Some(Placement::Matrix(m)) => turns = fx::mul_homography(&turns, &fx::homography_from_2d(&m)),
                Some(Placement::Space { matrix, flatten, .. }) => {
                    let (outer, base) = match &space {
                        Some((s, base)) if !flatten => (Some(s), *base),
                        _ => (None, turns),
                    };
                    let matrix = total(outer, &matrix, flatten);
                    turns = fx::mul_homography(&base, &fx::homography(&matrix));
                    if shares(l) {
                        inner = Some((Space { matrix, point: (0.0, 0.0) }, base));
                    }
                }
            }
            // (a node without a box, `display: contents`, a span or an
            // anonymous text, passes the space it is in on to its children,
            // as when it is drawn)
            if !self.passes_space(ctx, id, l) {
                space = inner;
            }
            if id != node
                && l.style.paint.clip
                && !skips.contains(&id)
                && let Some(s) = scroll.get(&id)
            {
                off = (off.0 + s.0, off.1 + s.1);
            }
        }
        fx::mul_homography(&turns, &fx::homography_from_2d(&[1.0, 0.0, 0.0, 1.0, -off.0, -off.1]))
    }

    /// The 2D transform for a node whose plane goes to the window by `h`:
    /// exact without perspective. With it, the 2D transform that is
    /// closest around the middle of the node's box.
    #[cold]
    pub(crate) fn flat_transform(&self, node: NodeId, h: &Homography) -> Transform {
        if let Some(t) = fx::homography_to_2d(h) {
            return t;
        }
        let (cx, cy) = self.layout(node).map_or((0.0, 0.0), |l| (l.rect.x + l.rect.width / 2.0, l.rect.y + l.rect.height / 2.0));
        let at = |x: f32, y: f32| fx::map_point3d(h, x, y);
        match (at(cx, cy), at(cx + 1.0, cy), at(cx, cy + 1.0)) {
            (Some(p), Some(px), Some(py)) => {
                let (a, b, c, d) = (px.0 - p.0, px.1 - p.1, py.0 - p.0, py.1 - p.1);
                [a, b, c, d, p.0 - a * cx - c * cy, p.1 - b * cx - d * cy]
            }
            // behind the eye: nothing sensible to say
            _ => [h[0], h[1], h[3], h[4], h[6], h[7]],
        }
    }
}

/// `base` with the pose of motion values on top: moved, turned and scaled
/// around the middle of the node's box.
#[cold]
fn posed(p: &crate::motion::Pose, l: &NodeLayout, off: (f32, f32), base: Option<Placement>) -> Placement {
    let (x, y) = (l.rect.x - off.0, l.rect.y - off.1);
    let m = p.matrix(x + l.rect.width / 2.0, y + l.rect.height / 2.0);
    match base {
        None if p.only_moves() => Placement::Offset((off.0 - p.tx(), off.1 - p.ty())),
        None => Placement::Matrix(m),
        Some(Placement::Offset(o)) if p.only_moves() => Placement::Offset((o.0 - p.tx(), o.1 - p.ty())),
        Some(Placement::Offset(o)) => Placement::Matrix(rf_render::mul(&m, &[1.0, 0.0, 0.0, 1.0, off.0 - o.0, off.1 - o.1])),
        Some(Placement::Matrix(b)) => Placement::Matrix(rf_render::mul(&m, &b)),
        Some(Placement::Space { matrix, flatten, backface_hidden }) => Placement::Space { matrix: m3::mul(&m3::from_2d(&m), &matrix), flatten, backface_hidden },
    }
}

/// The box the transform of a node is around (`transform-box`): its
/// border box, or its content box, moved by `off`.
#[inline]
pub(crate) fn transform_box(l: &NodeLayout, t: &rf_core::style::NodeTransform, off: (f32, f32)) -> [f32; 4] {
    let r = if t.content_box { l.content } else { l.rect };
    [r.x - off.0, r.y - off.1, r.width, r.height]
}

/// The 2D placement of a node with a transform.
#[inline]
fn placement_2d(l: &NodeLayout, off: (f32, f32)) -> Placement {
    let t = l.style.paint.transform.as_deref().expect("the caller saw a transform");
    let m = t.matrix(transform_box(l, t, off));
    if m[..4] == [1.0, 0.0, 0.0, 1.0] { Placement::Offset((off.0 - m[4], off.1 - m[5])) } else { Placement::Matrix(m) }
}
