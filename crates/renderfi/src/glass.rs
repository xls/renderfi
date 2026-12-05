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
        stats: false,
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

// ---- what is behind the glass ----------------------------------------------------

/// A glass smaller than this (its shorter side, px) with `glass-tint: auto`
/// turns light or dark with its backdrop. Larger glass (menus, sidebars)
/// adapts its tint but does not flip, as in Apple's glass.
pub const FLIP_SIZE: f32 = 64.0;
/// A light glass turns dark when the backdrop's mean luminance falls below
/// this, and a dark one turns light above [`LIGHT_ABOVE`]: between the
/// two nothing changes, so a glass over the edge of a light and a dark
/// part does not flicker.
pub const DARK_BELOW: f32 = 0.45;
pub const LIGHT_ABOVE: f32 = 0.55;
/// How long the tint and the shadow take to move to a new value (s).
pub const EASE: f64 = 0.15;
/// The tints of `glass-tint: auto`: light, and dark.
pub const LIGHT_TINT: u32 = 0x24FF_FFFF;
pub const DARK_TINT: u32 = 0x3310_1114;
/// The deviation of the luminance that counts as text or a picture
/// behind the glass (after its blur): the contrast is this much or more.
pub const BUSY: f32 = 0.08;
/// The shadow's factor moves in steps of this: a small change of the
/// backdrop (a scroll of plain text) does not make a new frame.
pub const SHADOW_STEP: f32 = 0.05;

/// The factor of the alpha of a glass's shadow (`glass-shadow: auto`) over
/// a backdrop of the mean luminance `luminance` and the deviation
/// `contrast`. As in Apple's glass, the shadow is stronger over text and
/// pictures and weaker over a plain light page: from 0.6 (plain) to 1.6
/// (busy), and half of that over a plain light page. In steps of
/// [`SHADOW_STEP`].
pub fn shadow_factor(luminance: f32, contrast: f32) -> f32 {
    let busy = (contrast / BUSY).clamp(0.0, 1.0);
    let t = ((luminance - 0.6) / 0.3).clamp(0.0, 1.0);
    let plain_light = t * t * (3.0 - 2.0 * t) * (1.0 - busy);
    let k = (0.6 + busy) * (1.0 - 0.5 * plain_light);
    (k / SHADOW_STEP).round() * SHADOW_STEP
}

/// A value that moves to a new one in [`EASE`] seconds (smoothstep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ease {
    from: f32,
    to: f32,
    start: f64,
    /// The last frame drew the value `to`.
    done: bool,
}

impl Ease {
    fn at_once(v: f32) -> Ease {
        Ease { from: v, to: v, start: 0.0, done: true }
    }

    pub(crate) fn at(&self, now: f64) -> f32 {
        if self.done {
            return self.to;
        }
        let t = (((now - self.start) / EASE).clamp(0.0, 1.0)) as f32;
        self.from + (self.to - self.from) * t * t * (3.0 - 2.0 * t)
    }

    fn go(&mut self, to: f32, now: f64) {
        if to != self.to {
            *self = Ease { from: self.at(now), to, start: now, done: false };
        }
    }
}

/// What the UI made of what is behind one glass (`Ui::set_glass_stats`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub luminance: f32,
    pub contrast: f32,
    /// The glass flips (a small glass with `glass-tint: auto`).
    pub flips: bool,
    /// It is dark now (`:glass-dark`).
    pub dark: bool,
    /// The tint, from light (0) to dark (1).
    pub tone: Ease,
    /// The factor of the shadow's alpha.
    pub shadow: Ease,
}

impl Look {
    /// The tint of `glass-tint: auto` at `now`.
    pub(crate) fn tint(&self, now: f64) -> u32 {
        let t = self.tone.at(now);
        let mix = |shift: u32| {
            let (a, b) = (((LIGHT_TINT >> shift) & 0xFF) as f32, ((DARK_TINT >> shift) & 0xFF) as f32);
            ((a + (b - a) * t).round() as u32) << shift
        };
        mix(24) | mix(16) | mix(8) | mix(0)
    }
}

/// Does the glass of the style `g` on a box with the shorter side `side`
/// turn light or dark with its backdrop?
pub(crate) fn flips(g: &GlassStyle, side: f32) -> bool {
    g.tint.is_none() && side < FLIP_SIZE
}

/// Does the renderer measure the backdrop of this glass (`Glass::stats`)?
pub(crate) fn measured(g: &GlassStyle, side: f32) -> bool {
    g.shadow || flips(g, side)
}

impl FrameState {
    /// Take the numbers the renderer measured behind the glass
    /// (`Ui::set_glass_stats`) at the time `now`. Returns the nodes whose
    /// `glass-dark` must change. A change of the tint or the shadow draws
    /// the node again; nothing else is styled or laid out.
    pub(crate) fn glass_seen(&mut self, stats: &[rf_render::GlassStats], now: f64) -> Vec<(NodeId, bool)> {
        let mut flipped = Vec::new();
        for s in stats {
            let id = NodeId(s.key);
            let Some(l) = self.layout(id) else { continue };
            let Some(g) = l.style.paint.effects.as_deref().and_then(|e| e.glass_on()).copied() else { continue };
            let side = l.rect.width.min(l.rect.height);
            let small = flips(&g, side);
            let shadow = shadow_factor(s.luminance, s.contrast);
            let old = self.glass_looks.get(&id).copied();
            let look = match old {
                // the first numbers: no motion, and no band to stay in
                None => {
                    let dark = s.luminance < 0.5;
                    Look { luminance: s.luminance, contrast: s.contrast, flips: small, dark: small && dark, tone: Ease::at_once(if small && dark { 1.0 } else { 0.0 }), shadow: Ease::at_once(shadow) }
                }
                Some(mut look) => {
                    (look.luminance, look.contrast, look.flips) = (s.luminance, s.contrast, small);
                    let dark = small && if look.dark { s.luminance <= LIGHT_ABOVE } else { s.luminance < DARK_BELOW };
                    look.dark = dark;
                    look.tone.go(if dark { 1.0 } else { 0.0 }, now);
                    look.shadow.go(shadow, now);
                    look
                }
            };
            if old.is_none_or(|o| o.dark != look.dark) {
                flipped.push((id, look.dark));
            }
            // (new numbers that change nothing on the screen draw nothing)
            let seen = |l: &Look| (l.flips, l.dark, l.tone, l.shadow);
            let drawn = old.is_none_or(|o| seen(&o) != seen(&look));
            self.glass_looks.insert(id, look);
            if drawn {
                self.kept.touch(id);
                self.visual_version += 1;
                self.animating |= !look.tone.done || !look.shadow.done;
            }
        }
        flipped
    }

    /// Move the tints and shadows of glass that change on to `now` (paint
    /// only). Each draws once more at its end value, then nothing.
    pub(crate) fn step_glass(&mut self, now: f64) {
        self.glass_now = now;
        if self.glass_looks.is_empty() {
            return;
        }
        let (kept, mut moving) = (&mut self.kept, false);
        for (id, look) in self.glass_looks.iter_mut() {
            for e in [&mut look.tone, &mut look.shadow] {
                if !e.done {
                    kept.touch(*id);
                    if now >= e.start + EASE {
                        e.done = true;
                    } else {
                        moving = true;
                    }
                }
            }
        }
        self.animating |= moving;
        if self.glass_looks.len() > 64 {
            // (glass that is gone)
            let gone: Vec<NodeId> = self.glass_looks.keys().copied().filter(|&n| self.layout(n).is_none()).collect();
            for n in gone {
                self.glass_looks.remove(&n);
            }
        }
    }

    /// The glass of a node as its look says: the tint of a glass that flips,
    /// and whether the renderer measures its backdrop. `side`: the shorter
    /// side of its box.
    pub(crate) fn looked(&self, glass: &mut Glass, g: &GlassStyle, id: NodeId, side: f32) {
        glass.stats = measured(g, side);
        if let Some(look) = self.glass_looks.get(&id).filter(|l| l.flips && flips(g, side)) {
            glass.tint = look.tint(self.glass_now);
        }
    }

    /// The factor of the alpha of the shadow of a glass node.
    pub(crate) fn glass_shadow(&self, g: &GlassStyle, id: NodeId) -> f32 {
        if !g.shadow {
            return 1.0;
        }
        self.glass_looks.get(&id).map_or(1.0, |l| l.shadow.at(self.glass_now))
    }
}

impl crate::Ui {
    /// What the renderer measured behind the glass of the last frames: the
    /// mean luminance and the contrast of the blurred backdrop of each
    /// glass that asked (`GpuRenderer::take_glass_stats`,
    /// `FatmapRenderer::take_glass_stats`; rf-app's `follow_glass` gives
    /// them, and the CPU renderer of `render_into` does it by itself).
    ///
    /// - The alpha of the box-shadow of a glass with `glass-shadow: auto`
    ///   follows: stronger over text and pictures, weaker over a plain
    ///   light page ([`shadow_factor`]).
    /// - A small glass (shorter side under 64px) with `glass-tint: auto`
    ///   turns dark over a dark backdrop (luminance under 0.45) and light
    ///   over a light one (over 0.55): its tint moves in 150 ms, and
    ///   `:glass-dark` matches it (`glass-dark` is set), so the skin can
    ///   turn its text and symbols light. Large glass does not flip.
    ///
    /// The numbers come a frame or two after the frame that measured them;
    /// a change draws again, and an idle UI stays idle.
    pub fn set_glass_stats(&mut self, stats: &[rf_render::GlassStats]) {
        let now = self.now();
        for (id, dark) in self.frame.glass_seen(stats, now) {
            if self.ctx.get_set(id, rf_core::atoms::GLASS_DARK).is_some_and(|v| *v == rf_core::Value::Bool(dark)) || (!dark && self.ctx.get_set(id, rf_core::atoms::GLASS_DARK).is_none()) {
                continue;
            }
            let _ = self.ctx.set(id, rf_core::atoms::GLASS_DARK, dark);
        }
    }
}
