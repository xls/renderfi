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
//!
//! `glass-glow` lights a glass from inside, as a finger on Apple's glass
//! does (see "the glow of a touch" below).
//!
//! `glass-spill` lets the colour next to a large glass spill onto its rim
//! (the renderer does that) and onto its shadow (see [`spill_tint`]).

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
/// (`glass-depth`; `auto` grows with the size, see
/// `rf_render::glass::depth`).
pub(crate) fn depth(g: &GlassStyle, side: f32) -> f32 {
    g.depth.unwrap_or_else(|| rf_render::glass::depth(rf_render::glass::thickness(side)))
}

/// The `Cmd::Glass` of the style `g` for `shapes`. `e`: the effects that
/// hold the `backdrop-filter`. `text`: the text color of the node, for
/// `glass-tint: auto`. `key`: the name a GPU keeps the backdrop under.
pub(crate) fn glass_of(g: &GlassStyle, e: &NodeEffects, text: u32, shapes: Vec<GlassShape>, merge: f32, key: u64) -> Glass {
    // larger glass is deeper: it scatters the light more (a softer blur)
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
        glow: None,
        presence: g.presence,
        spill: g.spill,
    }
}

/// How much the colour next to a glass of the style `g` (shorter side
/// `side`, px) spills onto it: `glass-spill`, or for auto
/// `rf_render::glass::SPILL_AUTO` on a large glass and 0 on a small one.
pub(crate) fn spill_of(g: &GlassStyle, side: f32) -> f32 {
    g.spill.unwrap_or(if side >= rf_render::glass::SPILL_SIZE { rf_render::glass::SPILL_AUTO } else { 0.0 }).clamp(0.0, 1.0)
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
        let mut glows = Vec::new();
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
            let s = match self.placement(ctx, scroll, c, l, off) {
                None => shape(rect(off), radii, 1.0),
                Some(Placement::Offset(moved)) => shape(rect(moved), radii, 1.0),
                // turned or scaled: the box around it, the corners scaled
                Some(Placement::Matrix(m)) => shape(rf_render::map_rect(&m, &rect(off)), radii, m[0].hypot(m[1]).min(m[2].hypot(m[3]))),
                // (a child in 3D keeps its flat box)
                Some(Placement::Space { .. }) => shape(rect(off), radii, 1.0),
            };
            if let Some(g) = ps.effects.as_deref().and_then(|e| e.glass_on()).filter(|g| g.glow > 0.0) {
                glows.push(self.own_glow(ctx, scroll, c, l, s.rect, g.glow));
            }
            shapes.push(s);
            first = first.or(Some(l));
        }
        let l = first?;
        let e = l.style.paint.effects.as_deref()?;
        let g = e.glass_on()?;
        // (a glass that is not there: nothing to draw)
        if g.presence <= 0.0 {
            return None;
        }
        let mut glass = glass_of(g, e, l.style.text.color, shapes, merge, id.0);
        // a child that glows lights the whole group: the strongest one
        glass.glow = glows.into_iter().max_by(|a, b| a.strength.total_cmp(&b.strength));
        Some(glass)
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
    /// The colour around the glass that spills onto its shadow (straight
    /// r g b, chroma), in steps of [`SPILL_STEP`].
    pub spill: [f32; 4],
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
    g.shadow || flips(g, side) || spill_of(g, side) > 0.0
}

/// How much the shadow of a glass moves toward the colour that spills
/// onto it, for a `glass-spill` of 1 and colour all around: the colour of
/// the shadow is mixed by `SHADOW_SPILL * spill * chroma` (at most 1).
pub const SHADOW_SPILL: f32 = 2.0;
/// The colour of the shadow is this much of the colour that spills (a
/// shadow is darker than what casts its light).
pub const SHADOW_SPILL_DARK: f32 = 0.6;
/// The spill's colour and strength move in steps of this: a small change
/// behind the glass makes no new frame.
pub const SPILL_STEP: f32 = 1.0 / 32.0;

/// The colour a glass's shadow moves toward, and how far (its alpha), for
/// the colour around the glass `around` (straight r g b and its chroma,
/// `rf_render::GlassStats::spill`) and the spill `spill` of the glass.
/// 0: the shadow stays as written. As Apple's glass: a red block next to
/// a sidebar tints the sidebar's shadow red.
pub fn spill_tint(around: [f32; 4], spill: f32) -> u32 {
    let amount = (SHADOW_SPILL * spill * around[3]).clamp(0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let ch = |c: f32| ((c * SHADOW_SPILL_DARK).clamp(0.0, 1.0) * 255.0).round() as u32;
    ((amount * 255.0).round() as u32) << 24 | ch(around[0]) << 16 | ch(around[1]) << 8 | ch(around[2])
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
            let around = s.spill.map(|c| (c / SPILL_STEP).round() * SPILL_STEP);
            let old = self.glass_looks.get(&id).copied();
            let look = match old {
                // the first numbers: no motion, and no band to stay in
                None => {
                    let dark = s.luminance < 0.5;
                    Look { luminance: s.luminance, contrast: s.contrast, flips: small, dark: small && dark, tone: Ease::at_once(if small && dark { 1.0 } else { 0.0 }), shadow: Ease::at_once(shadow), spill: around }
                }
                Some(mut look) => {
                    (look.luminance, look.contrast, look.flips) = (s.luminance, s.contrast, small);
                    let dark = small && if look.dark { s.luminance <= LIGHT_ABOVE } else { s.luminance < DARK_BELOW };
                    look.dark = dark;
                    look.tone.go(if dark { 1.0 } else { 0.0 }, now);
                    look.shadow.go(shadow, now);
                    look.spill = around;
                    look
                }
            };
            if old.is_none_or(|o| o.dark != look.dark) {
                flipped.push((id, look.dark));
            }
            // (new numbers that change nothing on the screen draw nothing)
            let seen = |l: &Look| (l.flips, l.dark, l.tone, l.shadow, l.spill);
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
    /// only), and the glows (see "the glow of a touch"). Each draws once
    /// more at its end value, then nothing. `reduced`: the user asked for
    /// less motion.
    pub(crate) fn step_glass(&mut self, ctx: &Context, now: f64, reduced: bool) {
        self.glass_now = now;
        self.glass_reduced = reduced;
        if !cfg!(feature = "liquid-glass") {
            return;
        }
        if !self.glows.get_mut().is_empty() {
            self.step_glows(ctx, now);
        }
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
        if glass.stats && !self.glass_looks.contains_key(&id) {
            self.glass_unseen.set(true);
        }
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

    /// The colour the shadow of a glass node moves toward ([`spill_tint`]),
    /// 0 for none. `side`: the shorter side of its box.
    pub(crate) fn glass_spill(&self, g: &GlassStyle, id: NodeId, side: f32) -> u32 {
        let spill = spill_of(g, side) * g.presence;
        if spill <= 0.0 {
            return 0;
        }
        self.glass_looks.get(&id).map_or(0, |l| spill_tint(l.spill, spill))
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
    ///   light page (`shadow_factor`).
    /// - A small glass (shorter side under 64px) with `glass-tint: auto`
    ///   turns dark over a dark backdrop (luminance under 0.45) and light
    ///   over a light one (over 0.55): its tint moves in 150 ms, and
    ///   `:glass-dark` matches it (`glass-dark` is set), so the skin can
    ///   turn its text and symbols light. Large glass does not flip.
    ///
    /// The numbers come a frame or two after the frame that measured them;
    /// a change draws again, and an idle UI stays idle. Before the first
    /// numbers of a glass, `prepare_frame` gives guessed ones (from the
    /// display list), so its first frame already looks as it settles.
    pub fn set_glass_stats(&mut self, stats: &[rf_render::GlassStats]) {
        if !cfg!(feature = "liquid-glass") {
            return;
        }
        let now = self.now();
        for (id, dark) in self.frame.glass_seen(stats, now) {
            if self.ctx.get_set(id, rf_core::atoms::GLASS_DARK).is_some_and(|v| *v == rf_core::Value::Bool(dark)) || (!dark && self.ctx.get_set(id, rf_core::atoms::GLASS_DARK).is_none()) {
                continue;
            }
            let _ = self.ctx.set(id, rf_core::atoms::GLASS_DARK, dark);
        }
    }
}

// ---- the first look of a glass ---------------------------------------------------

/// What the renderer will most likely measure behind each glass of `list`
/// that is measured (`Glass::stats`) and for which `unseen` says yes (its
/// key): the numbers of [`rf_render::glass::stats`] over the plain fills,
/// gradients and pictures drawn before it, on `clear`. The renderer's own
/// numbers come a frame or two later (on the GPU they are read back): with
/// this guess the first frame already shows the glass as it settles (light
/// or dark, its shadow), not the look of a glass over nothing.
///
/// Text, paths, shadows and filters count as not there; what is inside a
/// 3D transform too. No spill. Only for the frame in which a glass comes.
pub(crate) fn guess_stats(list: &rf_render::DisplayList, clear: u32, unseen: impl Fn(u64) -> bool) -> Vec<rf_render::GlassStats> {
    let flat = list.flatten();
    let mut out = Vec::new();
    for (i, c) in flat.cmds.iter().enumerate() {
        let rf_render::Cmd::Glass(g) = c else { continue };
        let Some(key) = g.cache.filter(|&k| g.stats && unseen(k)) else { continue };
        let Some(b) = g.shapes.iter().map(|s| [s.rect.x, s.rect.y, s.rect.x + s.rect.width, s.rect.y + s.rect.height]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { continue };
        let before = &flat.cmds[..i];
        let [luminance, contrast] = rf_render::glass::stats(b, |p| backdrop_at(before, p, clear));
        out.push(rf_render::GlassStats { key, luminance, contrast, spill: [0.0; 4] });
    }
    out
}

/// The colour (premultiplied r g b a, 0 to 1) that `cmds` leave at the
/// point `p` of the frame, over `clear`: the plain fills, gradients and
/// pictures, through their clips, 2D transforms and layer opacities.
fn backdrop_at(cmds: &[rf_render::Cmd], p: [f32; 2], clear: u32) -> [f32; 4] {
    use rf_render::{BoxFill, Cmd, Fill};
    use rf_render::styled::{gradient_at, premultiplied};
    let mut out = premultiplied(clear);
    // the point in the coordinates of each open transform (None: a 3D one)
    let mut at: Vec<Option<(f32, f32)>> = vec![Some((p[0], p[1]))];
    // the open clips (is the point in?), the open layers' opacity
    let (mut clips, mut alpha): (Vec<bool>, Vec<f32>) = (Vec::new(), vec![1.0]);
    let inside = |r: &Rect, q: (f32, f32)| q.0 >= r.x && q.1 >= r.y && q.0 < r.x + r.width && q.1 < r.y + r.height;
    for c in cmds {
        let here = *at.last().expect("never empty");
        let shown = clips.iter().all(|&b| b);
        let a = *alpha.last().expect("never empty");
        let color = match c {
            Cmd::PushTransform { transform, .. } => {
                at.push(here.and_then(|q| rf_render::invert(transform).map(|m| rf_render::map_point(&m, q.0, q.1))));
                None
            }
            Cmd::PushTransform3d { .. } => {
                at.push(None);
                None
            }
            Cmd::PopTransform => {
                if at.len() > 1 {
                    at.pop();
                }
                None
            }
            Cmd::PushClip { rect, .. } => {
                clips.push(here.is_some_and(|q| inside(rect, q)));
                None
            }
            Cmd::PopClip => {
                clips.pop();
                None
            }
            Cmd::PushLayer(l) => {
                alpha.push(a * l.opacity);
                None
            }
            Cmd::PopLayer => {
                if alpha.len() > 1 {
                    alpha.pop();
                }
                None
            }
            _ if !shown => None,
            Cmd::Rect { rect, fill, .. } => here.filter(|&q| inside(rect, q)).map(|q| match *fill {
                Fill::Solid(c) => premultiplied(c),
                Fill::VerticalGradient(top, bottom) => {
                    let t = ((q.1 - rect.y) / rect.height.max(1e-3)).clamp(0.0, 1.0);
                    let (x, y) = (premultiplied(top), premultiplied(bottom));
                    [0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * t)
                }
            }),
            Cmd::StyledBox(b) => here.filter(|&q| inside(&b.rect, q)).and_then(|q| match &b.fill {
                BoxFill::None => None,
                BoxFill::Solid(c) => Some(premultiplied(*c)),
                BoxFill::Linear { from, to, stops, repeating } => {
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let t = ((q.0 - from.0) * dx + (q.1 - from.1) * dy) / (dx * dx + dy * dy).max(1e-6);
                    Some(gradient_at(stops, *repeating, t))
                }
                BoxFill::Radial { center, radii, stops, repeating } => {
                    let t = (((q.0 - center.0) / radii.0.max(1e-3)).powi(2) + ((q.1 - center.1) / radii.1.max(1e-3)).powi(2)).sqrt();
                    Some(gradient_at(stops, *repeating, t))
                }
            }),
            Cmd::Image { rect, image, opacity, .. } if image.width > 0 && image.height > 0 && image.pixels.len() >= (image.width * image.height) as usize => here.filter(|&q| inside(rect, q)).map(|q| {
                let x = (((q.0 - rect.x) / rect.width * image.width as f32) as u32).min(image.width - 1);
                let y = (((q.1 - rect.y) / rect.height * image.height as f32) as u32).min(image.height - 1);
                let px = image.pixels[(y * image.width + x) as usize];
                let ch = |s: u32| ((px >> s) & 0xFF) as f32 / 255.0 * opacity;
                [ch(16), ch(8), ch(0), ch(24)]
            }),
            _ => None,
        };
        if let Some(c) = color {
            // source over, with the opacity of the open layers
            let c = c.map(|v| v * a);
            out = [0, 1, 2, 3].map(|i| c[i] + out[i] * (1.0 - c[3]));
        }
    }
    out
}

// ---- the glow of a touch -------------------------------------------------------

/// How long the glow of a touch takes to reach its full size (s).
pub const GLOW_GROW: f64 = 0.3;
/// The size of the glow when it starts, as a part of its full size.
pub const GLOW_START: f32 = 0.15;
/// The full glow reaches this many times the distance from its center to
/// the farthest corner of the node: past the node's edge, onto the glass
/// next to it. With reduced motion it is 1: the glow ends at the node.
pub const GLOW_REACH: f32 = 1.5;
/// Sibling glass closer than this (px) gets the glow of a glass that
/// glows: [`GLOW_SPREAD`] of it at no gap, less as the gap grows.
pub const GLOW_GAP: f32 = 16.0;
/// The part of the glow a sibling glass at no gap gets.
pub const GLOW_SPREAD: f32 = 0.5;
/// A press this recent (s) is where a glow that starts now starts. An
/// older one is not: the glow starts in the middle of the node.
pub const GLOW_FRESH: f64 = 0.5;

/// Where the glow of one glass node started (in px from the top left
/// corner of its border box) and when (UI clock).
///
/// A glow is the light from inside that a finger makes on Apple's glass:
/// it starts under the finger, spreads over the element, and onto the
/// glass near it. In renderfi the strength is `glass-glow` (a skin sets it
/// on `:active` with a transition, which makes the fade); renderfi gives
/// the center and the size:
///
/// - The center is the last press of the primary button, if it was in
///   the node and is recent ([`GLOW_FRESH`]); else the node's middle. A
///   new press in a node that still glows starts its glow again there.
/// - The radius grows in [`GLOW_GROW`] from [`GLOW_START`] to
///   [`GLOW_REACH`] times the distance to the farthest corner.
/// - In a `glass-merge` group the glow of a child lights the whole group
///   (the shapes are one glass): it reaches the shapes next to it.
/// - Sibling glass closer than [`GLOW_GAP`] gets the glow too, weaker
///   ([`GLOW_SPREAD`]).
/// - With reduced motion the glow does not grow and does not spread.
///
/// The glow is a light in the one glass draw: the backdrop is not blurred
/// again. A node is drawn again only while its glow grows or its
/// strength changes (and its neighbours with it); when the strength is 0
/// the record goes. So an idle UI draws nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glow {
    pub at: [f32; 2],
    pub start: f64,
    /// The strength of the last update (a change draws the neighbours).
    pub last: f32,
    /// It drew at its full size.
    pub grown: bool,
}

/// The gap between two boxes (0 when they touch or overlap).
fn gap(a: Rect, b: Rect) -> f32 {
    let x = (a.x - (b.x + b.width)).max(b.x - (a.x + a.width)).max(0.0);
    let y = (a.y - (b.y + b.height)).max(b.y - (a.y + a.height)).max(0.0);
    x.hypot(y)
}

impl FrameState {
    /// The glow of the glass node `id` (laid out as `l`, drawn in the box
    /// `at`) with the style `g`: its own (`glass-glow`), or the one a
    /// sibling glass near it spreads, whichever is stronger. `None`: none.
    pub(crate) fn glow_of(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, at: Rect, g: &GlassStyle) -> Option<rf_render::GlassGlow> {
        let own = (g.glow > 0.0).then(|| self.own_glow(ctx, scroll, id, l, at, g.glow));
        if self.glass_reduced || self.glows.borrow().is_empty() {
            return own;
        }
        let spread = self.spread_glow(ctx, id, l, at);
        match (own, spread) {
            (Some(a), Some(b)) => Some(if b.strength > a.strength { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// The glow of a node that glows with `strength`, in the box `at`
    /// where it is drawn.
    pub(crate) fn own_glow(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, at: Rect, strength: f32) -> rf_render::GlassGlow {
        let w = self.glow_record(ctx, scroll, id, l);
        let k = [at.width / l.rect.width.max(1e-3), at.height / l.rect.height.max(1e-3)];
        rf_render::GlassGlow { at: [at.x + w.at[0] * k[0], at.y + w.at[1] * k[1]], radius: self.glow_radius(&w, l.rect.width, l.rect.height) * k[0].min(k[1]), strength }
    }

    /// The glow a sibling glass near `id` spreads to it.
    fn spread_glow(&self, ctx: &Context, id: NodeId, l: &NodeLayout, at: Rect) -> Option<rf_render::GlassGlow> {
        let parent = ctx.node(id)?.parent?;
        let k = [at.width / l.rect.width.max(1e-3), at.height / l.rect.height.max(1e-3)];
        let mut best: Option<rf_render::GlassGlow> = None;
        for (&src, w) in self.glows.borrow().iter() {
            if src == id || ctx.node(src).and_then(|n| n.parent) != Some(parent) {
                continue;
            }
            let Some(sl) = self.layout(src) else { continue };
            let Some(sg) = sl.style.paint.effects.as_deref().and_then(|e| e.glass_on()).filter(|g| g.glow > 0.0) else { continue };
            let apart = gap(l.rect, sl.rect);
            if apart >= GLOW_GAP {
                continue;
            }
            let strength = sg.glow * GLOW_SPREAD * (1.0 - apart / GLOW_GAP);
            if best.is_some_and(|b| b.strength >= strength) {
                continue;
            }
            // the center, in the box of this node
            let center = [at.x + (sl.rect.x + w.at[0] - l.rect.x) * k[0], at.y + (sl.rect.y + w.at[1] - l.rect.y) * k[1]];
            best = Some(rf_render::GlassGlow { at: center, radius: self.glow_radius(w, sl.rect.width, sl.rect.height) * k[0].min(k[1]), strength });
        }
        best
    }

    /// The record of the glow of `id`: made now when it has none, or when
    /// a press in it came after its glow started.
    fn glow_record(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout) -> Glow {
        let (w, h) = (l.rect.width, l.rect.height);
        let press = self.last_press.map(|(p, t)| {
            let (x, y) = self.point_in_box(ctx, scroll, id, p[0], p[1]);
            ([x, y], t)
        });
        let press = press.filter(|(p, _)| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w && p[1] <= h);
        let mut glows = self.glows.borrow_mut();
        if let Some(old) = glows.get(&id)
            && press.is_none_or(|(_, t)| t <= old.start)
        {
            return *old;
        }
        let now = self.glass_now;
        let glow = match press {
            Some((p, t)) if now - t < GLOW_FRESH => Glow { at: p, start: t, last: 0.0, grown: false },
            // (no press: from the middle, at its full size)
            _ => Glow { at: [w * 0.5, h * 0.5], start: now - GLOW_GROW, last: 0.0, grown: false },
        };
        glows.insert(id, glow);
        glow
    }

    /// The radius of the glow `w` of a node `width` x `height` px now.
    fn glow_radius(&self, w: &Glow, width: f32, height: f32) -> f32 {
        let far = (w.at[0].max(width - w.at[0])).hypot(w.at[1].max(height - w.at[1]));
        if self.glass_reduced {
            return far;
        }
        let t = (((self.glass_now - w.start) / GLOW_GROW).clamp(0.0, 1.0)) as f32;
        let eased = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t);
        far * GLOW_REACH * (GLOW_START + (1.0 - GLOW_START) * eased)
    }

    /// Take away the glows whose strength is 0, and draw again the glass
    /// whose glow changes: the node while it grows, and its neighbours
    /// that its glow reaches while it grows or its strength changes.
    fn step_glows(&mut self, ctx: &Context, now: f64) {
        let mut glows = std::mem::take(self.glows.get_mut());
        let mut changed = Vec::new();
        let mut growing = false;
        glows.retain(|&id, w| {
            let strength = self.layout(id).and_then(|l| l.style.paint.effects.as_deref()).and_then(|e| e.glass_on()).map_or(0.0, |g| g.glow);
            let grows = !self.glass_reduced && now < w.start + GLOW_GROW;
            // (once more at its full size)
            let ends = !grows && !w.grown;
            w.grown |= ends;
            if grows || ends || strength != w.last {
                changed.push(id);
            }
            growing |= grows && strength > 0.0;
            w.last = strength;
            strength > 0.0
        });
        *self.glows.get_mut() = glows;
        for id in changed {
            self.touch_glow(ctx, id);
        }
        self.animating |= growing;
    }

    /// Draw `id` again, and what its glow reaches: its glass group, or
    /// the sibling glass near it.
    fn touch_glow(&mut self, ctx: &Context, id: NodeId) {
        let mut touched = vec![id];
        if let (Some(parent), Some(l)) = (ctx.node(id).and_then(|n| n.parent), self.layout(id)) {
            if self.layout(parent).is_some_and(|p| p.style.paint.effects.as_deref().is_some_and(|e| e.glass_merge().is_some())) {
                touched.push(parent);
            } else if !self.glass_reduced {
                let near = |c: &NodeId| *c != id && self.layout(*c).is_some_and(|s| s.style.paint.effects.as_deref().is_some_and(|e| e.glass_on().is_some()) && gap(l.rect, s.rect) < GLOW_GAP);
                touched.extend(ctx.node(parent).map(|p| p.children.iter().filter(|c| near(c)).copied().collect::<Vec<_>>()).unwrap_or_default());
            }
        }
        for n in touched {
            self.kept.touch(n);
        }
        self.visual_version += 1;
    }
}
