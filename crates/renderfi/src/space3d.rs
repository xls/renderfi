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
//!   middle of each box ([`FrameState::depth_order`]). Planes that cross
//!   are not split.
//! - A `preserve-3d` node is flat all the same when it clips
//!   (`overflow`), fades (`opacity`), or has an effect (`filter`,
//!   `mix-blend-mode`, `mask-image`, `clip-path`, `will-change`), as in CSS
//!   ([`shares`]).

use crate::frame::{FrameState, NodeLayout, Placement};
use rf_core::transform3d as m3;
use rf_core::{Context, NodeId};
use rf_render::effect::{self as fx, Homography};
use rf_render::{Matrix3d, Transform};
use std::collections::HashMap;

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
    let p = &l.style.paint;
    p.transform.as_ref().is_some_and(|t| t.preserve_3d) && !p.clip && p.opacity >= 1.0 && p.effects.is_none() && l.clip().is_none()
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
        // a native widget placed it with a transform (placing.rs)
        if l.placing().is_some() {
            return self.placement_placed(ctx, scroll, id, l, off);
        }
        let t = l.style.paint.transform.as_deref()?;
        // (`spaces`: some node is `preserve-3d`, so a parent may be)
        if t.preserve_3d || t.backface_hidden || self.spaces || t.list.is_3d() {
            return self.placement_3d(ctx, scroll, id, l, off);
        }
        Some(placement_2d(l, off))
    }

    /// `placement` for a node that may need a 4x4 matrix.
    #[cold]
    fn placement_3d(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> Option<Placement> {
        let t = l.style.paint.transform.as_deref()?;
        let parent = ctx.node(id).and_then(|n| n.parent).and_then(|p| self.layout(p).map(|pl| (p, pl)));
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
        let moved = !t.list.is_none();
        if !(t.list.is_3d() || t.preserve_3d || ((shared || t.backface_hidden) && moved) || (shared && t.backface_hidden)) {
            return Some(placement_2d(l, off));
        }
        let own = t.matrix3d([l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height]);
        let matrix = perspective.map_or(own, |p| m3::mul(&p, &own));
        Some(Placement::Space { matrix, flatten: !shared, backface_hidden: t.backface_hidden })
    }

    /// The children of a `preserve-3d` node in paint order: from back to
    /// front by the depth of the middle of each box. `space` is the node's
    /// matrix in its 3D space and `off` the offset of the children.
    /// Children at the same depth keep their order.
    #[cold]
    pub(crate) fn depth_order(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, space: &Matrix3d, off: (f32, f32)) -> Vec<NodeId> {
        let Some(n) = ctx.node(id) else { return Vec::new() };
        let mut order: Vec<(f32, NodeId)> = n
            .children
            .iter()
            .map(|&c| {
                let depth = self.layout(c).map_or(0.0, |l| {
                    let own = match self.placement(ctx, scroll, c, l, off) {
                        Some(Placement::Space { matrix, flatten: false, .. }) => m3::mul(space, &matrix),
                        // a flat picture in the node's plane
                        _ => *space,
                    };
                    let (x, y) = (l.rect.x - off.0 + l.rect.width / 2.0, l.rect.y - off.1 + l.rect.height / 2.0);
                    let z = own[2] * x + own[6] * y + own[14];
                    let w = own[3] * x + own[7] * y + own[15];
                    if w > 1e-6 { z / w } else { f32::MAX }
                });
                (depth, c)
            })
            .collect();
        // (stable: equal depths stay in tree order)
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        order.into_iter().map(|(_, c)| c).collect()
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
        for &id in chain.iter().rev() {
            let Some(l) = self.layout(id) else { continue };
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
            space = inner;
            if id != node
                && l.style.paint.clip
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

/// The 2D placement of a node with a transform.
#[inline]
fn placement_2d(l: &NodeLayout, off: (f32, f32)) -> Placement {
    let t = l.style.paint.transform.as_deref().expect("the caller saw a transform");
    let m = t.matrix([l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height]);
    if m[..4] == [1.0, 0.0, 0.0, 1.0] { Placement::Offset((off.0 - m[4], off.1 - m[5])) } else { Placement::Matrix(m) }
}
