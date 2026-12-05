//! The glass material in paint: `material: liquid-glass` and the `glass-`
//! properties (`rf_core::effects::GlassStyle`). These are properties of
//! renderfi, not of the web.
//!
//! A node with the material is one `Cmd::Glass` with its rounded box as
//! the shape, drawn where a `backdrop-filter` is drawn: before the node's
//! own background. Its `backdrop-filter` is the filter of the glass, so it
//! adds no `Cmd::Backdrop`.
//!
//! A container with `glass-merge` is a glass group: its children with the
//! material are the shapes of one `Cmd::Glass`, drawn by the container
//! before its children. Each child's box is taken where the child is
//! drawn (its transform and its layout glide count), so children that
//! move toward each other flow together. The group is collected in every
//! frame that draws the container. The numbers of the glass and the
//! filter come from the first such child.

use crate::frame::{FrameState, NodeLayout, Placement};
use rf_core::effects::{GlassProfile, GlassStyle, NodeEffects};
use rf_core::{Context, NodeId};
use rf_render::{Glass, GlassShape, Rect};
use std::collections::HashMap;

/// The shape of a box with the radii `radii` (across and down for each
/// corner): the glass has circles, so the smaller of the two counts.
pub(crate) fn shape(rect: Rect, radii: [[f32; 2]; 4], grow: f32) -> GlassShape {
    GlassShape { rect, radii: radii.map(|[x, y]| x.min(y).max(0.0) * grow) }
}

/// How deep the glass of the style `g` looks for a box whose shorter side
/// is `side` px: the factor of its blur and of its shadow
/// (`glass-depth`; `auto` grows with the thickness, see
/// `rf_render::glass::depth`).
pub(crate) fn depth(g: &GlassStyle, side: f32) -> f32 {
    g.depth.unwrap_or_else(|| rf_render::glass::depth(g.thickness.unwrap_or_else(|| rf_render::glass::thickness(side))))
}

/// The `Cmd::Glass` of the style `g` for `shapes`. `e`: the effects that
/// hold the `backdrop-filter`. `text`: the text color of the node, for
/// `glass-tint: auto`. `key`: the name a GPU keeps the backdrop under.
pub(crate) fn glass_of(g: &GlassStyle, e: &NodeEffects, text: u32, shapes: Vec<GlassShape>, merge: f32, key: u64) -> Glass {
    // larger glass is thicker: it scatters the light more (a softer blur)
    let side = shapes.iter().map(|s| s.rect.width.min(s.rect.height)).fold(f32::MAX, f32::min);
    let deep = depth(g, side);
    // (the functions of the backdrop-filter; a url() filter is not used
    // in a glass: the glass makes its own refraction)
    let mut filter = crate::svg_filters::plain_filter(&e.backdrop);
    if deep != 1.0 && filter.iter().any(|op| matches!(op, rf_render::effect::FilterOp::Blur(_))) {
        use rf_render::effect::FilterOp;
        filter = filter.iter().map(|op| if let FilterOp::Blur(sigma) = op { FilterOp::Blur(sigma * deep) } else { op.clone() }).collect();
    }
    Glass {
        shapes,
        merge,
        filter,
        refraction: g.refraction,
        edge: g.edge,
        profile: match g.profile {
            GlassProfile::Squircle => rf_render::GlassProfile::Squircle,
            GlassProfile::Circle => rf_render::GlassProfile::Circle,
            GlassProfile::Concave => rf_render::GlassProfile::Concave,
            GlassProfile::Lip => rf_render::GlassProfile::Lip,
        },
        thickness: g.thickness,
        dispersion: g.dispersion,
        highlight: g.highlight,
        light: g.light,
        elevation: g.elevation,
        tint: g.tint_for(text),
        adapt: g.adapt,
        shade: g.shade,
        cache: Some(key),
    }
}

impl FrameState {
    /// Is `id` a child of a glass group (a container with `glass-merge`)?
    /// Then the container draws its glass.
    pub(crate) fn in_glass_group(&self, ctx: &Context, id: NodeId) -> bool {
        let parent = ctx.node(id).and_then(|n| n.parent).and_then(|p| self.layout(p));
        parent.is_some_and(|p| p.style.paint.effects.as_deref().is_some_and(|e| e.glass_merge().is_some()))
    }

    /// The glass of the group `id` (a container with `glass-merge:
    /// merge`): one shape for each child with the material, where the
    /// child is drawn. `off`: the offset the children are drawn with.
    /// `None`: no child has the material.
    #[cold]
    pub(crate) fn glass_group(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, off: (f32, f32), merge: f32) -> Option<Glass> {
        let mut shapes = Vec::new();
        let mut first: Option<&NodeLayout> = None;
        for &c in &ctx.node(id)?.children {
            let Some(l) = self.layout(c) else { continue };
            let ps = &l.style.paint;
            let on = ps.effects.as_deref().is_some_and(|e| e.glass_on().is_some());
            if !on || l.style.text.hidden || l.is_span || l.style.layout.display == rf_layout::Display::None || ps.opacity <= 0.0 {
                continue;
            }
            // a layout glide: drawn this far from its place
            let off = self.glides.offset(c).map_or(off, |g| (off.0 - g.0, off.1 - g.1));
            let rect = |off: (f32, f32)| Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height);
            let radii = ps.radii_in(l.rect.width, l.rect.height);
            shapes.push(match self.placement(ctx, scroll, c, l, off) {
                None => shape(rect(off), radii, 1.0),
                Some(Placement::Offset(moved)) => shape(rect(moved), radii, 1.0),
                // turned or scaled: the box around it, the corners scaled
                Some(Placement::Matrix(m)) => shape(rf_render::map_rect(&m, &rect(off)), radii, m[0].hypot(m[1]).min(m[2].hypot(m[3]))),
                // (a child in 3D keeps its flat box)
                Some(Placement::Space { .. }) => shape(rect(off), radii, 1.0),
            });
            first = first.or(Some(l));
        }
        let l = first?;
        let e = l.style.paint.effects.as_deref()?;
        Some(glass_of(e.glass_on()?, e, l.style.text.color, shapes, merge, id.0))
    }
}
