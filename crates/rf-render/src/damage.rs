//! Damage: which pixels of a frame differ from the frame before.
//!
//! A [`DamageTracker`] walks the display list of each frame and keeps one
//! small record per drawing command: a hash of everything that decides its
//! pixels (the command, the clips and transforms around it, its offset) and
//! the box of device pixels it can touch. Comparing the records of two
//! frames gives the commands that came, went or changed; their boxes,
//! merged into a few rectangles, are the damage.
//!
//! # Why this is exact
//!
//! The records of the old frame and the new frame are matched in order
//! (a common subsequence: equal hash, same order). Take a pixel outside
//! every box of an unmatched record. All commands that can touch it are
//! matched, so the old and the new frame run the same commands over it, in
//! the same order, each with the same input. The pixel is the same. So a
//! backend that draws only the damage again, and keeps the other pixels,
//! shows the same picture as one that draws everything.
//!
//! The boxes must hold every pixel a command can touch. They are a little
//! too large on purpose (one pixel around shapes).
//!
//! The hash has 128 bits: two frames that differ get the same hash about
//! once in 2^64 commands.
//!
//! # Backdrop filters
//!
//! A `Cmd::Backdrop` reads the pixels that are drawn before it under its
//! box, and nothing else. So the proof above needs one more rule: a
//! backend may only draw a backdrop again when it draws all of its box
//! again. [`DamageTracker::update`] grows the damage for that: a box of
//! damage that touches the box of a backdrop takes all of it in, again and
//! again until nothing changes (one backdrop can sit over another). A
//! backdrop that no damage touches is not run and keeps its pixels.
//!
//! A renderer that keeps the filtered picture of a backdrop (the GPU
//! builder) asks [`DamageTracker::backdrop_changed`]: did anything that is
//! drawn before the backdrop and can touch its box change?

use crate::effect::{FilterOp, Layer};
use crate::glyph::{Smoothing, TextRender};
use crate::styled::{BorderStyle, BoxFill, BoxShadow, Radii, ShadowCut, StyledBox};
use crate::{Cmd, DisplayList, Fill, GlyphInstance, LineCap, LineJoin, Paint, PathVerb, Rect, StrokeStyle, Transform};
use rf_util::FastMap;

/// A box of device pixels: `x0 <= x < x1`, `y0 <= y < y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl PixelRect {
    pub const EMPTY: PixelRect = PixelRect { x0: 0, y0: 0, x1: 0, y1: 0 };

    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> PixelRect {
        PixelRect { x0, y0, x1, y1 }
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }
    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }
    pub fn area(&self) -> u64 {
        self.width() as u64 * self.height() as u64
    }
    pub fn intersect(&self, o: &PixelRect) -> PixelRect {
        PixelRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn intersects(&self, o: &PixelRect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
    /// The box around both. An empty box adds nothing.
    pub fn union(&self, o: &PixelRect) -> PixelRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        PixelRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

/// A 128 bit hash made of two 64 bit lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Hash128(pub u64, pub u64);

#[inline]
fn fold(x: u64, y: u64) -> u64 {
    let m = (x as u128).wrapping_mul(y as u128);
    (m as u64) ^ ((m >> 64) as u64)
}

impl Hash128 {
    const K0: u64 = 0x9E37_79B9_7F4A_7C15;
    const K1: u64 = 0xC2B2_AE3D_27D4_EB4F;

    pub const fn seed(n: u64) -> Hash128 {
        Hash128(n ^ 0x243F_6A88_85A3_08D3, n ^ 0x1319_8A2E_0370_7344)
    }
    #[inline]
    pub fn u64(&mut self, v: u64) {
        self.0 = fold(self.0 ^ v, Self::K0);
        self.1 = fold(self.1 ^ v, Self::K1).rotate_left(23) ^ self.0;
    }
    #[inline]
    pub fn u32s(&mut self, a: u32, b: u32) {
        self.u64((a as u64) << 32 | b as u64);
    }
    #[inline]
    pub fn f32s(&mut self, a: f32, b: f32) {
        self.u32s(a.to_bits(), b.to_bits());
    }
    #[inline]
    pub fn rect(&mut self, r: &Rect) {
        self.f32s(r.x, r.y);
        self.f32s(r.width, r.height);
    }
    #[inline]
    pub fn transform(&mut self, t: &Transform) {
        self.f32s(t[0], t[1]);
        self.f32s(t[2], t[3]);
        self.f32s(t[4], t[5]);
    }
    #[inline]
    pub fn hash(&mut self, h: Hash128) {
        self.u64(h.0);
        self.u64(h.1);
    }
    /// This hash with `h` added.
    #[inline]
    pub fn with(mut self, h: Hash128) -> Hash128 {
        self.hash(h);
        self
    }
}

fn hash_render(h: &mut Hash128, r: &TextRender) {
    let s = match r.smoothing {
        Smoothing::None => 0,
        Smoothing::Gray => 1,
        Smoothing::Lcd(order) => 2 + order as u32,
    };
    h.u32s(s << 2 | (r.snap as u32) << 1 | r.hint as u32, r.contrast.to_bits());
}

fn hash_paint(h: &mut Hash128, p: &Paint) {
    match p {
        Paint::Solid(c) => h.u32s(1, *c),
        Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
            h.u32s(2, *spread as u32);
            h.f32s(*x1, *y1);
            h.f32s(*x2, *y2);
            h.transform(transform);
            stops.iter().for_each(|(o, c)| h.u32s(o.to_bits(), *c));
        }
        Paint::Radial { cx, cy, r, fx, fy, stops, spread, transform } => {
            h.u32s(3, *spread as u32);
            h.f32s(*cx, *cy);
            h.f32s(*fx, *fy);
            h.f32s(*r, 0.0);
            h.transform(transform);
            stops.iter().for_each(|(o, c)| h.u32s(o.to_bits(), *c));
        }
    }
}

fn hash_stroke(h: &mut Hash128, s: &StrokeStyle) {
    let cap = match s.cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    };
    let join = match s.join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    };
    h.u32s(cap << 8 | join, s.dash.len() as u32);
    h.f32s(s.width, s.miter_limit);
    h.f32s(s.dash_offset, 0.0);
    s.dash.iter().for_each(|d| h.f32s(*d, 0.0));
}

/// The hash of what a run of glyphs shows, without its place in the frame
/// (clips, transforms, the offset of a nested list).
pub fn hash_glyphs(color: u32, glyphs: &[GlyphInstance], render: &TextRender) -> Hash128 {
    let mut h = Hash128::seed(3);
    h.u32s(color, glyphs.len() as u32);
    hash_render(&mut h, render);
    for g in glyphs {
        h.u64((g.font.0 as u64) << 32 | (g.glyph.0 as u64) << 16);
        h.f32s(g.x, g.y);
        // nearly all glyphs of a run have one size: a third word only when it is needed
        h.1 ^= g.size.to_bits() as u64;
    }
    h
}

/// The hash of a drawing command without its place in the frame. `None`
/// for the commands that draw nothing themselves (clips, transforms,
/// nested lists).
fn hash_cmd(cmd: &Cmd) -> Option<Hash128> {
    let mut h;
    match cmd {
        Cmd::Rect { rect, radius, fill } => {
            h = Hash128::seed(1);
            h.rect(rect);
            match *fill {
                Fill::Solid(c) => h.u32s(c, 0),
                Fill::VerticalGradient(a, b) => {
                    h.u32s(a, 1);
                    h.u32s(b, 0);
                }
            }
            h.f32s(*radius, 0.0);
        }
        Cmd::Border { rect, radius, width, color } => {
            h = Hash128::seed(2);
            h.rect(rect);
            h.f32s(*radius, *width);
            h.u32s(*color, 0);
        }
        Cmd::Glyphs { color, origin, glyphs, render } => {
            h = hash_glyphs(*color, glyphs, render);
            h.f32s(origin.0, origin.1);
        }
        Cmd::Path { path, transform, fill, stroke } => {
            h = Hash128::seed(4);
            // the id stands for the verbs: a path never changes
            h.u64(path.id());
            h.transform(transform);
            if let Some((paint, rule)) = fill {
                h.u32s(5, *rule as u32);
                hash_paint(&mut h, paint);
            }
            if let Some((paint, style)) = stroke {
                h.u32s(6, 0);
                hash_paint(&mut h, paint);
                hash_stroke(&mut h, style);
            }
        }
        Cmd::Image { rect, image, opacity, sampling, .. } => {
            h = Hash128::seed(7);
            h.rect(rect);
            // new pixels have a new version
            h.u64(image.id());
            h.u64(image.version());
            h.u32s(opacity.to_bits(), image.pixels.is_empty() as u32 | (*sampling as u32) << 1);
        }
        Cmd::Shadow { rect, radius, blur, color } => {
            h = Hash128::seed(8);
            h.rect(rect);
            h.f32s(*radius, *blur);
            h.u32s(*color, 0);
        }
        Cmd::StyledBox(b) => h = hash_styled_box(b),
        Cmd::BoxShadow(s) => h = hash_box_shadow(s),
        Cmd::PushClip { .. } | Cmd::PopClip | Cmd::PushTransform { .. } | Cmd::PopTransform | Cmd::List { .. } => return None,
        Cmd::PushLayer(_) | Cmd::PopLayer | Cmd::Backdrop { .. } | Cmd::Glass(_) | Cmd::PushTransform3d { .. } => return None,
    }
    Some(h)
}

fn hash_radii(h: &mut Hash128, radii: &Radii) {
    for c in radii.0 {
        h.f32s(c[0], c[1]);
    }
}

fn hash_styled_box(b: &StyledBox) -> Hash128 {
    let mut h = Hash128::seed(40);
    h.rect(&b.rect);
    hash_radii(&mut h, &b.radii);
    let stops = |h: &mut Hash128, stops: &[(f32, u32)], repeating: bool| {
        h.u32s(stops.len() as u32, repeating as u32);
        stops.iter().for_each(|(o, c)| h.u32s(o.to_bits(), *c));
    };
    match &b.fill {
        BoxFill::None => h.u64(0),
        BoxFill::Solid(c) => h.u32s(*c, 1),
        BoxFill::Linear { from, to, stops: st, repeating } => {
            h.u64(2);
            h.f32s(from.0, from.1);
            h.f32s(to.0, to.1);
            stops(&mut h, st, *repeating);
        }
        BoxFill::Radial { center, radii, stops: st, repeating } => {
            h.u64(3);
            h.f32s(center.0, center.1);
            h.f32s(radii.0, radii.1);
            stops(&mut h, st, *repeating);
        }
    }
    for side in &b.border {
        let style = match side.style {
            BorderStyle::None => 0,
            BorderStyle::Solid => 1,
            BorderStyle::Dashed => 2,
            BorderStyle::Dotted => 3,
        };
        h.u32s(side.color, style);
        h.f32s(side.width, 0.0);
    }
    h
}

fn hash_box_shadow(s: &BoxShadow) -> Hash128 {
    let mut h = Hash128::seed(41);
    h.rect(&s.rect);
    hash_radii(&mut h, &s.radii);
    h.f32s(s.blur, 0.0);
    match &s.cut {
        ShadowCut::None => h.u32s(s.color, 0),
        ShadowCut::Inside { rect, radii } | ShadowCut::Outside { rect, radii } => {
            h.u32s(s.color, 1 + matches!(s.cut, ShadowCut::Outside { .. }) as u32);
            h.rect(rect);
            hash_radii(&mut h, radii);
        }
    }
    h
}

fn hash_filter(h: &mut Hash128, ops: &[FilterOp]) {
    for op in ops {
        match op {
            FilterOp::Blur(sigma) => h.f32s(*sigma, 1.0),
            FilterOp::Color(m) => {
                h.u64(2);
                for pair in m.0.chunks(2) {
                    h.f32s(pair[0], pair[1]);
                }
            }
            FilterOp::DropShadow { dx, dy, blur, color } => {
                h.f32s(*dx, *dy);
                h.f32s(*blur, 3.0);
                h.u32s(*color, 3);
            }
            // (the id names the graph and its pictures)
            FilterOp::Graph(g) => {
                h.u64(4);
                h.u64(g.id);
                h.f32s(g.graph.region[0], g.graph.region[1]);
                h.f32s(g.graph.region[2], g.graph.region[3]);
            }
        }
    }
}

/// A scope has a `Cmd::Backdrop` that reads what is behind the scope.
const HAS_BACKDROP: u8 = 1;
/// A scope shows a render target.
const HAS_TARGET: u8 = 2;

/// Everything that decides the picture of a layer but its content.
/// Returns `HAS_TARGET` when its mask shows a render target.
fn hash_layer(h: &mut Hash128, layer: &Layer) -> u8 {
    h.rect(&layer.bounds);
    h.f32s(layer.opacity, 0.0);
    h.u32s(layer.blend as u32, layer.filter.is_some() as u32);
    if let Some(filter) = &layer.filter {
        hash_filter(h, filter);
    }
    match &layer.mask {
        Some(mask) => {
            h.u64(21);
            // a backdrop in a mask reads the mask's own picture
            hash_scope(h, &mask.cmds) & HAS_TARGET
        }
        None => 0,
    }
}

/// The hash of all of `cmds`, with the clips, transforms, layers and nested
/// lists in them: what is inside a layer or a 3D transform is one record.
/// Returns what is among them: `HAS_BACKDROP` (not for one inside a layer:
/// it reads the layer's own picture) and `HAS_TARGET`.
fn hash_scope(h: &mut Hash128, cmds: &[Cmd]) -> u8 {
    let mut has = 0;
    // layers that are open: a backdrop in one does not count
    let mut layers = 0u32;
    for cmd in cmds {
        match cmd {
            Cmd::PushClip { rect, radius } => {
                h.u64(30);
                h.rect(rect);
                h.f32s(*radius, 0.0);
            }
            Cmd::PopClip => h.u64(31),
            Cmd::PushTransform { transform, animating } => {
                h.u64(32);
                h.transform(transform);
                h.u64(*animating as u64);
            }
            Cmd::PopTransform => h.u64(33),
            Cmd::List { list, offset } => {
                h.u64(34);
                h.f32s(offset.0, offset.1);
                let inside = hash_scope(h, &list.cmds);
                has |= if layers > 0 { inside & HAS_TARGET } else { inside };
                h.u64(35);
            }
            Cmd::PushLayer(layer) => {
                h.u64(36);
                has |= hash_layer(h, layer);
                layers += 1;
            }
            Cmd::PopLayer => {
                h.u64(37);
                layers = layers.saturating_sub(1);
            }
            Cmd::Backdrop { rect, radii, filter, cache: _ } => {
                h.u64(38);
                hash_backdrop(h, rect, radii, filter);
                if layers == 0 {
                    has |= HAS_BACKDROP;
                }
            }
            Cmd::Glass(glass) => {
                h.u64(40);
                hash_glass(h, glass);
                if layers == 0 {
                    has |= HAS_BACKDROP;
                }
            }
            Cmd::Image { image, .. } if image.target_name().is_some() => {
                has |= HAS_TARGET;
                h.hash(hash_cmd(cmd).expect("draws"));
            }
            Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, cut } => {
                h.u64(39);
                for pair in matrix.chunks(2) {
                    h.f32s(pair[0], pair[1]);
                }
                h.u32s(*flatten as u32 | (*backface_hidden as u32) << 1, *animating as u32);
                hash_cut(h, cut.as_deref());
            }
            _ => h.hash(hash_cmd(cmd).expect("draws")),
        }
    }
    has
}

/// The cut of a `PushTransform3d` (nearly always none).
fn hash_cut(h: &mut Hash128, cut: Option<&crate::effect::Cut>) {
    for line in cut.into_iter().flatten() {
        h.f32s(line[0], line[1]);
        h.f32s(line[2], 1.0);
    }
}

/// What decides the pixels of a `Cmd::Backdrop` but what is behind it.
fn hash_backdrop(h: &mut Hash128, rect: &Rect, radii: &Radii, filter: &[FilterOp]) {
    h.rect(rect);
    hash_radii(h, radii);
    hash_filter(h, filter);
}

/// What decides the pixels of a `Cmd::Glass` but what is behind it.
fn hash_glass(h: &mut Hash128, glass: &crate::Glass) {
    for s in &glass.shapes {
        h.rect(&s.rect);
        h.f32s(s.radii[0], s.radii[1]);
        h.f32s(s.radii[2], s.radii[3]);
    }
    hash_filter(h, &glass.filter);
    h.f32s(glass.merge, glass.refraction);
    h.f32s(glass.edge.unwrap_or(-1.0), glass.dispersion);
    h.f32s(glass.highlight, glass.light);
    h.f32s(glass.adapt, glass.shade);
    h.f32s(glass.elevation, glass.thickness.unwrap_or(-1.0));
    h.u32s(glass.tint, glass.shapes.len() as u32);
    h.u32s(glass.profile.code() as u32, 0);
    h.f32s(glass.presence, glass.spill.unwrap_or(-1.0));
    if let Some(g) = &glass.glow {
        h.f32s(g.at[0], g.at[1]);
        h.f32s(g.radius, g.strength);
    }
}

/// A record that reads the pixels drawn before it: a `Cmd::Backdrop`, or
/// a 3D transform with one inside.
#[derive(Clone, Copy, Debug)]
struct Reader {
    /// `Cmd::Backdrop::cache`.
    cache: Option<u64>,
    /// Its record in `items`: the box is what it reads and writes.
    item: u32,
    /// Something drawn before it that can touch its box changed since the
    /// frame before (or the record itself did).
    changed: bool,
    /// A change of the record itself does not count for `changed`: a
    /// glass, whose own numbers (the light, the tint) change what it
    /// draws, not what it reads. Who keeps its backdrop compares the box
    /// and the filter.
    reads_only: bool,
}

/// What a tracker knows about one drawing command of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// Everything that decides the command's pixels.
    pub key: Hash128,
    /// The command alone, without its place (clips, transforms, offset).
    pub content: Hash128,
    /// The device pixels it can touch, inside the clips and the target.
    pub bounds: PixelRect,
}

/// The size of the device pixels a run of glyphs touches. A backend knows
/// this from its glyph cache; the tracker asks for it.
pub trait TextBounds {
    /// The box of a run drawn from glyph masks on the pixel grid. `content`
    /// is [`hash_glyphs`] of the run. `offset` (logical pixels) is added to
    /// every glyph. `lcd`: the run may be drawn as LCD text.
    fn mask_bounds(&mut self, content: Hash128, color: u32, glyphs: &[GlyphInstance], render: &TextRender, offset: (f32, f32), lcd: bool) -> PixelRect;
}

/// [`TextBounds`] without a glyph cache: a box that is larger than any
/// glyph around every glyph (three times its size on each side). `0`:
/// device pixels per logical pixel.
pub struct LooseText(pub f32);

impl TextBounds for LooseText {
    fn mask_bounds(&mut self, _: Hash128, _: u32, glyphs: &[GlyphInstance], _: &TextRender, offset: (f32, f32), _: bool) -> PixelRect {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for g in glyphs {
            let m = 3.0 * g.size.abs() + 1.0;
            b = [b[0].min(g.x - m), b[1].min(g.y - m), b[2].max(g.x + m), b[3].max(g.y + m)];
        }
        if b[0] > b[2] {
            return PixelRect::EMPTY;
        }
        device_box(&Rect::new(b[0] + offset.0, b[1] + offset.1, b[2] - b[0], b[3] - b[1]), None, self.0)
    }
}

/// The view a frame is drawn for. When it changes, everything is damaged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The target in device pixels.
    pub size: (u32, u32),
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// The color the frame starts from.
    pub clear: u32,
}

impl View {
    fn full(&self) -> PixelRect {
        PixelRect::new(0, 0, self.size.0 as i32, self.size.1 as i32)
    }
    /// LCD text can be drawn (the target is opaque).
    pub fn lcd(&self) -> bool {
        self.clear >> 24 == 0xFF
    }
}

/// Damage is reported as at most this many rectangles.
pub const MAX_RECTS: usize = 8;

/// When this share of the target is damaged, the whole frame is drawn.
const FULL_SHARE: f64 = 0.6;

/// Finds the damage between the frames it is shown, one after the other.
#[derive(Default)]
pub struct DamageTracker {
    view: Option<View>,
    /// The records of the last frame, and scratch for the next one.
    items: Vec<Item>,
    old: Vec<Item>,
    rects: Vec<PixelRect>,
    /// Scratch of the diff: where each hash is in the old frame.
    places: FastMap<Hash128, (u32, u32)>,
    order: Vec<u32>,
    matched: Vec<u32>,
    /// The box of each path (in its own coordinates) by `Path::id`, with
    /// the frame that used it last.
    paths: FastMap<u64, ([f32; 4], u64)>,
    frame: u64,
    /// The records of this frame that read what is behind them, in order.
    readers: Vec<Reader>,
    /// Scratch of the diff: the box of each record that came, went or
    /// changed, with its place in the new frame (see [`at_item`] and
    /// [`before_item`]).
    changes: Vec<(u32, PixelRect)>,
    /// See [`DamageTracker::set_targets_change`].
    targets_change: bool,
}

/// The state of the walk over a display list.
struct Walk<'a> {
    view: View,
    items: &'a mut Vec<Item>,
    text: &'a mut dyn TextBounds,
    paths: &'a mut FastMap<u64, ([f32; 4], u64)>,
    frame: u64,
    /// Open clips: the device box of all of them together, and the hash
    /// of the state (clips and transforms) outside.
    clips: Vec<(PixelRect, Hash128)>,
    /// Open transforms (to device pixels), the hash of the state outside,
    /// and `unmoved` outside.
    transforms: Vec<(Transform, Hash128, bool)>,
    /// The hash of all open clips and transforms.
    state: Hash128,
    /// The box of all open clips.
    clip: PixelRect,
    /// No open transform turns, scales or animates: text is on the pixel grid.
    unmoved: bool,
    readers: &'a mut Vec<Reader>,
    /// A record that shows a render target is new in every frame.
    targets_change: bool,
}

/// The device box of `r`: `to_device` after the scale, one pixel larger on
/// each side (antialiasing, and rounding of the last bit).
fn device_box(r: &Rect, to_device: Option<&Transform>, scale: f32) -> PixelRect {
    let d = match to_device {
        None => Rect::new(r.x * scale, r.y * scale, r.width * scale, r.height * scale),
        Some(t) => crate::map_rect(t, r),
    };
    if !(d.x.is_finite() && d.y.is_finite() && d.width.is_finite() && d.height.is_finite()) {
        // a broken transform: anything can happen
        return PixelRect::new(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2);
    }
    let clamp = |v: f32| v.clamp(-1.0e9, 1.0e9) as i32;
    PixelRect::new(clamp(d.x.floor()) - 1, clamp(d.y.floor()) - 1, clamp((d.x + d.width).ceil()) + 1, clamp((d.y + d.height).ceil()) + 1)
}

/// The box around the points of a path (control points too: a curve stays
/// inside them).
fn path_box(verbs: &[PathVerb]) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut add = |x: f32, y: f32| b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => add(x, y),
            PathVerb::QuadTo(cx, cy, x, y) => {
                add(cx, cy);
                add(x, y);
            }
            PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                add(ax, ay);
                add(bx, by);
                add(x, y);
            }
            PathVerb::Close => {}
        }
    }
    b
}

impl Walk<'_> {
    fn device(&self) -> Option<&Transform> {
        self.transforms.last().map(|t| &t.0)
    }

    fn push(&mut self, content: Hash128, offset: (f32, f32), bounds: PixelRect) {
        let mut key = self.state;
        key.hash(content);
        key.f32s(offset.0, offset.1);
        let bounds = bounds.intersect(&self.clip);
        let bounds = if bounds.is_empty() { PixelRect::EMPTY } else { bounds };
        self.items.push(Item { key, content, bounds });
    }

    fn list(&mut self, cmds: &[Cmd], offset: (f32, f32)) {
        let scale = self.view.scale;
        // commands before this index are part of a record already (a layer's content)
        let mut skip_to = 0;
        for (i, cmd) in cmds.iter().enumerate() {
            if i < skip_to {
                continue;
            }
            let (dx, dy) = if self.transforms.is_empty() { offset } else { (0.0, 0.0) };
            let at = |r: &Rect| Rect::new(r.x + dx, r.y + dy, r.width, r.height);
            match cmd {
                Cmd::List { list, offset: o } => {
                    if self.transforms.is_empty() || *o == (0.0, 0.0) {
                        self.list(&list.cmds, (dx + o.0, dy + o.1));
                    } else {
                        self.push_transform(&[1.0, 0.0, 0.0, 1.0, o.0, o.1], false, 9);
                        self.list(&list.cmds, (0.0, 0.0));
                        self.pop_transform();
                    }
                }
                Cmd::PushClip { rect, radius } => {
                    let r = at(rect);
                    let outer = self.state;
                    let mut h = Hash128::seed(10).with(outer);
                    h.rect(&r);
                    h.f32s(*radius, 0.0);
                    self.clips.push((self.clip, outer));
                    self.state = h;
                    self.clip = self.clip.intersect(&device_box(&r, self.device(), scale));
                }
                Cmd::PopClip => {
                    // like fatmap's restore: without a matching push it does nothing
                    if let Some((clip, state)) = self.clips.pop() {
                        (self.clip, self.state) = (clip, state);
                    }
                }
                // A layer is one record: its picture changes when anything
                // in it does. It can touch its bounds and what its filter
                // adds around them.
                Cmd::PushLayer(layer) => {
                    let end = crate::matching_pop(cmds, i);
                    skip_to = end + 1;
                    let mut h = Hash128::seed(20);
                    let has = hash_layer(&mut h, layer) | hash_scope(&mut h, &cmds[i + 1..end]);
                    self.new_target(&mut h, has);
                    let ops: &[FilterOp] = layer.filter.as_deref().unwrap_or(&[]);
                    // the layer's pixels are as large as the transform shows
                    // them, or (an animating one) as without it
                    let s = self.device().map_or(scale, |t| t[0].hypot(t[1]).max(t[2].hypot(t[3])));
                    let reach = |s: f32| if s > 0.0 { (crate::effect_cpu::filter_reach(ops, s) as f32 + 2.0) / s } else { 0.0 };
                    let reach = reach(s).max(reach(scale));
                    let b = at(&layer.bounds);
                    let r = Rect::new(b.x - reach, b.y - reach, b.width + 2.0 * reach, b.height + 2.0 * reach);
                    let bounds = device_box(&r, self.device(), scale);
                    self.push(h, (dx, dy), bounds);
                }
                Cmd::PopLayer => {}
                // It reads and writes the pixels under its box (the edges
                // repeat: see `effect_cpu::backdrop_rect`).
                Cmd::Backdrop { rect, radii, filter, cache } => {
                    let mut h = Hash128::seed(22);
                    hash_backdrop(&mut h, rect, radii, filter);
                    let b = device_box(&at(rect), self.device(), scale);
                    self.readers.push(Reader { cache: *cache, item: self.items.len() as u32, changed: true, reads_only: false });
                    self.push(h, (dx, dy), b);
                }
                // (a glass reads and writes like a backdrop; one that
                // spills reads the colour around it too)
                Cmd::Glass(glass) => {
                    let mut h = Hash128::seed(24);
                    hash_glass(&mut h, glass);
                    let (r, reach) = (glass.bounds(), glass.reach());
                    let r = Rect::new(r.x - reach, r.y - reach, r.width + 2.0 * reach, r.height + 2.0 * reach);
                    let b = device_box(&at(&r), self.device(), scale);
                    self.readers.push(Reader { cache: glass.cache, item: self.items.len() as u32, changed: true, reads_only: true });
                    self.push(h, (dx, dy), b);
                }
                // What is inside a 3D transform is one record that can
                // touch every pixel the clips leave.
                Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, cut } => {
                    let end = crate::matching_pop(cmds, i);
                    skip_to = end + 1;
                    let mut h = Hash128::seed(23);
                    for pair in matrix.chunks(2) {
                        h.f32s(pair[0], pair[1]);
                    }
                    h.u32s(*flatten as u32 | (*backface_hidden as u32) << 1, *animating as u32);
                    hash_cut(&mut h, cut.as_deref());
                    let has = hash_scope(&mut h, &cmds[i + 1..end]);
                    self.new_target(&mut h, has);
                    if has & HAS_BACKDROP != 0 {
                        self.readers.push(Reader { cache: None, item: self.items.len() as u32, changed: true, reads_only: false });
                    }
                    let bounds = self.clip;
                    self.push(h, (dx, dy), bounds);
                }
                Cmd::PushTransform { transform: t, animating } => self.push_transform(&[t[0], t[1], t[2], t[3], t[4] + dx, t[5] + dy], *animating, 11),
                Cmd::PopTransform => self.pop_transform(),
                Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } => {
                    let b = device_box(&at(rect), self.device(), scale);
                    self.push(hash_cmd(cmd).expect("draws"), (dx, dy), b);
                }
                Cmd::Image { rect, image, .. } => {
                    let b = device_box(&at(rect), self.device(), scale);
                    let mut h = hash_cmd(cmd).expect("draws");
                    if image.target_name().is_some() {
                        self.new_target(&mut h, HAS_TARGET);
                    }
                    self.push(h, (dx, dy), b);
                }
                Cmd::StyledBox(styled) => {
                    let b = device_box(&at(&styled.rect), self.device(), scale);
                    self.push(hash_cmd(cmd).expect("draws"), (dx, dy), b);
                }
                Cmd::BoxShadow(shadow) => {
                    // one more pixel around what the shadow can change
                    let r = at(&shadow.reach());
                    let more = 1.0 / scale + 1.0;
                    let r = Rect::new(r.x - more, r.y - more, r.width + 2.0 * more, r.height + 2.0 * more);
                    let b = device_box(&r, self.device(), scale);
                    self.push(hash_cmd(cmd).expect("draws"), (dx, dy), b);
                }
                Cmd::Shadow { rect, blur, .. } => {
                    // the blur reaches outside the box (device pixels, see fatmap.rs)
                    let reach = crate::shadow::reach(crate::shadow::sigma(blur * scale)).ceil() / scale + 1.0;
                    let r = at(rect);
                    let r = Rect::new(r.x - reach, r.y - reach, r.width + 2.0 * reach, r.height + 2.0 * reach);
                    let b = device_box(&r, self.device(), scale);
                    self.push(hash_cmd(cmd).expect("draws"), (dx, dy), b);
                }
                Cmd::Glyphs { color, origin, glyphs, render } => {
                    let content = hash_glyphs(*color, glyphs, render);
                    let on_grid = match self.device() {
                        None => true,
                        Some(t) => crate::glyph::moved(glyphs, *origin, t, scale).is_some(),
                    };
                    let b = match self.device() {
                        None => self.text.mask_bounds(content, *color, glyphs, render, (origin.0 + dx, origin.1 + dy), self.view.lcd()),
                        // only moved: the masks of the moved glyphs (their hash says where)
                        Some(t) if on_grid => {
                            let moved = crate::glyph::moved(glyphs, *origin, t, scale).expect("checked");
                            self.text.mask_bounds(hash_glyphs(*color, &moved, render), *color, &moved, render, (0.0, 0.0), self.view.lcd() && self.unmoved)
                        }
                        // outlines through a transform: a box around every glyph that
                        // is larger than any glyph (three times the size on each side)
                        Some(t) => glyphs.iter().fold(PixelRect::EMPTY, |b, g| {
                            let m = 3.0 * g.size.abs() + 1.0;
                            b.union(&device_box(&Rect::new(origin.0 + g.x - m, origin.1 + g.y - m, 2.0 * m, 2.0 * m), Some(t), scale))
                        }),
                    };
                    let mut content = content;
                    content.f32s(origin.0, origin.1);
                    self.push(content, (dx, dy), b);
                }
                Cmd::Path { path, transform, stroke, .. } => {
                    let frame = self.frame;
                    let b = if path.is_volatile() {
                        path_box(&path.verbs)
                    } else {
                        let entry = self.paths.entry(path.id()).or_insert_with(|| (path_box(&path.verbs), frame));
                        entry.1 = frame;
                        entry.0
                    };
                    // a stroke is half its width outside the path; corners and caps reach further
                    let grow = stroke.as_ref().map_or(0.0, |(_, s)| s.width.abs() * 0.5 * s.miter_limit.abs().max(1.5));
                    let r = Rect::new(b[0] - grow, b[1] - grow, b[2] - b[0] + 2.0 * grow, b[3] - b[1] + 2.0 * grow);
                    let t = match self.device() {
                        None => [transform[0], transform[1], transform[2], transform[3], transform[4] + dx, transform[5] + dy].map(|v| v * scale),
                        Some(outer) => crate::mul(outer, transform),
                    };
                    let bounds = if b[0] > b[2] { PixelRect::EMPTY } else { device_box(&r, Some(&t), scale) };
                    self.push(hash_cmd(cmd).expect("draws"), (dx, dy), bounds);
                }
            }
        }
    }

    /// A record that shows a render target (`has`) gets a new hash in every
    /// frame when targets change without a new display list.
    fn new_target(&self, h: &mut Hash128, has: u8) {
        if self.targets_change && has & HAS_TARGET != 0 {
            h.u64(self.frame);
        }
    }

    fn push_transform(&mut self, t: &Transform, animating: bool, tag: u64) {
        let scale = self.view.scale;
        let outer = self.device().copied().unwrap_or([scale, 0.0, 0.0, scale, 0.0, 0.0]);
        let mut h = Hash128::seed(tag).with(self.state);
        h.transform(t);
        h.u64(animating as u64);
        self.transforms.push((crate::mul(&outer, t), self.state, self.unmoved));
        self.state = h;
        self.unmoved = self.unmoved && crate::only_moves(t) && !animating;
    }

    fn pop_transform(&mut self) {
        if let Some((_, state, unmoved)) = self.transforms.pop() {
            (self.state, self.unmoved) = (state, unmoved);
        }
    }
}

impl DamageTracker {
    pub fn new() -> DamageTracker {
        DamageTracker::default()
    }

    /// Forget the last frame: the next one is damaged everywhere.
    pub fn reset(&mut self) {
        self.view = None;
    }

    /// The records of the frame given to the last [`DamageTracker::update`],
    /// one per drawing command, in the order a backend draws them (nested
    /// lists in place).
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The damage found by the last [`DamageTracker::update`].
    pub fn rects(&self) -> &[PixelRect] {
        &self.rects
    }

    /// Count every record that shows a render target as changed in every
    /// frame. For a renderer that shows targets and keeps pictures of what
    /// is drawn (the GPU builder): a target gets new pixels without a new
    /// display list. Off (the default): the CPU renderer shows no targets.
    pub fn set_targets_change(&mut self, on: bool) {
        self.targets_change = on;
    }

    /// For the `Cmd::Backdrop` with the cache key `key`, outside every
    /// layer and 3D transform: did the backdrop, or anything that is drawn
    /// before it and can touch its box, change in the last
    /// [`DamageTracker::update`]? `None`: there is no such backdrop.
    pub fn backdrop_changed(&self, key: u64) -> Option<bool> {
        self.readers.iter().find(|r| r.cache == Some(key)).map(|r| r.changed)
    }

    /// Grow `rects` until the box of every backdrop is whole inside one of
    /// them or apart from all of them (see the module text). They do not
    /// overlap afterwards.
    pub(crate) fn grow_to_backdrops(&self, rects: &mut Vec<PixelRect>) {
        if self.readers.is_empty() {
            return;
        }
        loop {
            let mut grew = false;
            for reader in &self.readers {
                let region = self.items[reader.item as usize].bounds;
                for r in rects.iter_mut() {
                    if r.intersects(&region) && r.intersect(&region) != region {
                        *r = r.union(&region);
                        grew = true;
                    }
                }
            }
            if !grew {
                return;
            }
            separate(rects);
        }
    }

    /// Set `Reader::changed` from the `changes` of the diff. A reader that
    /// changed is a change for the readers after it.
    fn mark_readers(&mut self) {
        for i in 0..self.readers.len() {
            let item = self.readers[i].item;
            let region = self.items[item as usize].bounds;
            let own = !self.readers[i].reads_only;
            let changed = self.changes.iter().any(|(at, r)| (*at < at_item(item) || (own && *at == at_item(item))) && r.intersects(&region));
            self.readers[i].changed = changed;
            if changed && !self.changes.contains(&(at_item(item), region)) {
                self.changes.push((at_item(item), region));
            }
        }
    }

    /// True when the last update damaged the whole target.
    pub fn is_full(&self) -> bool {
        self.view.is_some_and(|v| self.rects.len() == 1 && self.rects[0] == v.full())
    }

    /// Take the next frame. Returns the pixels that differ from the frame
    /// before: at most [`MAX_RECTS`] boxes that do not overlap. Empty: the
    /// frames are the same. The first frame, a new view and a frame that
    /// changes most of the target give the whole target.
    pub fn update(&mut self, list: &DisplayList, view: View, text: &mut dyn TextBounds) -> &[PixelRect] {
        rf_trace::zone!("cpu.damage");
        self.frame += 1;
        std::mem::swap(&mut self.items, &mut self.old);
        self.items.clear();
        self.readers.clear();
        let mut walk = Walk {
            view,
            items: &mut self.items,
            text,
            paths: &mut self.paths,
            frame: self.frame,
            clips: Vec::new(),
            transforms: Vec::new(),
            state: Hash128::seed(0),
            clip: view.full(),
            unmoved: true,
            readers: &mut self.readers,
            targets_change: self.targets_change,
        };
        walk.list(&list.cmds, (0.0, 0.0));
        if self.paths.len() > 1024 {
            let keep_after = self.frame.saturating_sub(120);
            self.paths.retain(|_, (_, used)| *used >= keep_after);
        }
        self.rects.clear();
        if self.view != Some(view) {
            self.view = Some(view);
            self.rects.push(view.full());
            return &self.rects;
        }
        self.diff();
        if !self.readers.is_empty() {
            self.mark_readers();
            let mut rects = std::mem::take(&mut self.rects);
            self.grow_to_backdrops(&mut rects);
            self.rects = rects;
        }
        let damaged: u64 = self.rects.iter().map(PixelRect::area).sum();
        if damaged as f64 > view.full().area() as f64 * FULL_SHARE {
            self.rects.clear();
            self.rects.push(view.full());
        }
        &self.rects
    }

    /// Match `old` and `items` in order; the boxes of what is left go to `rects`.
    fn diff(&mut self) {
        let (old, new) = (&self.old[..], &self.items[..]);
        let same = |a: &Item, b: &Item| a.key == b.key;
        let head = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
        let (old, new) = (&old[head..], &new[head..]);
        let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| same(a, b)).count();
        let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
        let mut rects = std::mem::take(&mut self.rects);
        // only a frame with a backdrop needs to know where the changes are
        let track = !self.readers.is_empty();
        let mut changes = std::mem::take(&mut self.changes);
        changes.clear();
        if old.len() == new.len() {
            // nothing came or went: match by place
            for (i, (a, b)) in old.iter().zip(new).enumerate() {
                if !same(a, b) {
                    add_rect(&mut rects, a.bounds);
                    add_rect(&mut rects, b.bounds);
                    if track {
                        changes.extend([(head + i, a.bounds), (head + i, b.bounds)].map(|(at, r)| (at_item(at as u32), r)));
                    }
                }
            }
        } else {
            // Match each new record with the first old record of the same
            // hash that is after the last match. `places`: the old places
            // of each hash, as a range of `order`.
            self.places.clear();
            for item in old {
                self.places.entry(item.key).or_insert((0, 0)).1 += 1;
            }
            let mut next = 0;
            for range in self.places.values_mut() {
                *range = (next, next + range.1);
                next = range.1;
                range.1 = range.0; // filled up to here
            }
            self.order.clear();
            self.order.resize(old.len(), 0);
            for (i, item) in old.iter().enumerate() {
                let range = self.places.get_mut(&item.key).expect("counted");
                self.order[range.1 as usize] = i as u32;
                range.1 += 1;
            }
            // for each old record: the new record it is matched with
            const NONE: u32 = u32::MAX;
            self.matched.clear();
            self.matched.resize(old.len(), NONE);
            let mut after = 0u32; // old records before this one are behind the last match
            for (i, item) in new.iter().enumerate() {
                let mut found = false;
                if let Some(range) = self.places.get_mut(&item.key) {
                    // skip places behind the last match: they stay unmatched
                    while range.0 < range.1 && self.order[range.0 as usize] < after {
                        range.0 += 1;
                    }
                    if range.0 < range.1 {
                        let place = self.order[range.0 as usize];
                        range.0 += 1;
                        self.matched[place as usize] = i as u32;
                        after = place + 1;
                        found = true;
                    }
                }
                if !found {
                    add_rect(&mut rects, item.bounds);
                    if track {
                        changes.push((at_item((head + i) as u32), item.bounds));
                    }
                }
            }
            for (item, matched) in old.iter().zip(&self.matched) {
                if *matched == NONE {
                    add_rect(&mut rects, item.bounds);
                }
            }
            if track {
                // an old record that went was drawn before the next one that stayed
                let mut next = (head + new.len()) as u32;
                for (item, matched) in old.iter().zip(&self.matched).rev() {
                    match *matched {
                        NONE => changes.push((before_item(next), item.bounds)),
                        place => next = head as u32 + place,
                    }
                }
            }
        }
        separate(&mut rects);
        self.rects = rects;
        self.changes = changes;
    }
}

/// The place of a change in the record `item` of the new frame, in the
/// order of [`DamageTracker::changes`]: after what went before it.
fn at_item(item: u32) -> u32 {
    item * 2 + 1
}

/// The place of a record that went and was drawn before the record `item`
/// of the new frame. A glass reads what went right before it (a page that
/// fades out under a bar): it is before the glass, not at it, so a glass
/// that only reads (`Reader::reads_only`) sees it.
fn before_item(item: u32) -> u32 {
    item * 2
}

/// The pixels a merge of `a` and `b` adds that are in neither.
fn waste(a: &PixelRect, b: &PixelRect) -> u64 {
    a.union(b).area().saturating_sub(a.area() + b.area())
}

/// Merging is free when the boxes overlap much, and cheap for small ones.
fn near(a: &PixelRect, b: &PixelRect) -> bool {
    waste(a, b) <= 4096 + (a.area() + b.area()) / 4
}

/// [`add_rect`] for many boxes in a row. Boxes that follow each other are
/// mostly near each other (the pieces of a line, the rows of a list):
/// they are joined first, and the list is searched once per group.
pub(crate) fn add_rects(rects: &mut Vec<PixelRect>, list: impl Iterator<Item = PixelRect>) {
    let mut group = PixelRect::EMPTY;
    for r in list.filter(|r| !r.is_empty()) {
        if group.is_empty() {
            group = r;
        } else if near(&group, &r) {
            group = group.union(&r);
        } else {
            add_rect(rects, group);
            group = r;
        }
    }
    add_rect(rects, group);
}

/// Add `r` to the list: into a box it touches or is near, else as a new
/// box. The list stays at most `MAX_RECTS` long.
pub(crate) fn add_rect(rects: &mut Vec<PixelRect>, r: PixelRect) {
    if r.is_empty() {
        return;
    }
    match rects.iter_mut().find(|have| near(have, &r)) {
        Some(have) => *have = have.union(&r),
        None => rects.push(r),
    }
    if rects.len() > MAX_RECTS {
        merge_cheapest(rects);
    }
}

/// Merge the two boxes whose merge adds the fewest pixels.
fn merge_cheapest(rects: &mut Vec<PixelRect>) {
    let mut best = (u64::MAX, 0, 1);
    for i in 0..rects.len() {
        for j in i + 1..rects.len() {
            let w = waste(&rects[i], &rects[j]);
            if w < best.0 {
                best = (w, i, j);
            }
        }
    }
    let merged = rects[best.1].union(&rects[best.2]);
    rects[best.1] = merged;
    rects.swap_remove(best.2);
}

/// Merge boxes until no two overlap.
pub(crate) fn separate(rects: &mut Vec<PixelRect>) {
    'again: loop {
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                if rects[i].intersects(&rects[j]) {
                    let merged = rects[i].union(&rects[j]);
                    rects[i] = merged;
                    rects.swap_remove(j);
                    continue 'again;
                }
            }
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Fill;

    /// No text in these tests.
    struct NoText;
    impl TextBounds for NoText {
        fn mask_bounds(&mut self, _: Hash128, _: u32, _: &[GlyphInstance], _: &TextRender, _: (f32, f32), _: bool) -> PixelRect {
            PixelRect::EMPTY
        }
    }

    const VIEW: View = View { size: (400, 300), scale: 1.0, clear: 0xFF00_0000 };

    fn rects(n: usize, changed: Option<usize>) -> DisplayList {
        let mut dl = DisplayList::new();
        for i in 0..n {
            let color = if changed == Some(i) { 0xFFFF_0000 } else { 0xFF00_8000 };
            dl.rect(Rect::new(10.0 + 30.0 * i as f32, 20.0, 20.0, 20.0), 0.0, Fill::Solid(color));
        }
        dl
    }

    #[test]
    fn the_first_frame_is_all_damage_and_the_same_frame_none() {
        let mut t = DamageTracker::new();
        assert_eq!(t.update(&rects(5, None), VIEW, &mut NoText), [PixelRect::new(0, 0, 400, 300)]);
        assert!(t.is_full());
        assert!(t.update(&rects(5, None), VIEW, &mut NoText).is_empty());
        // another scale: everything again
        let view = View { scale: 2.0, ..VIEW };
        assert_eq!(t.update(&rects(5, None), view, &mut NoText).len(), 1);
        assert!(t.is_full());
    }

    #[test]
    fn a_changed_command_damages_its_box() {
        let mut t = DamageTracker::new();
        t.update(&rects(5, None), VIEW, &mut NoText);
        // the third rect: 70..90 wide, one pixel more on each side
        assert_eq!(t.update(&rects(5, Some(2)), VIEW, &mut NoText), [PixelRect::new(69, 19, 91, 41)]);
        assert_eq!(t.items().len(), 5);
    }

    #[test]
    fn commands_that_come_and_go_damage_only_their_boxes() {
        let mut t = DamageTracker::new();
        t.update(&rects(5, None), VIEW, &mut NoText);
        // one more in front of all others: the others only move in the list
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(200.0, 200.0, 10.0, 10.0), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl.cmds.extend(rects(5, None).cmds);
        assert_eq!(t.update(&dl, VIEW, &mut NoText), [PixelRect::new(199, 199, 211, 211)]);
        // and gone again
        assert_eq!(t.update(&rects(5, None), VIEW, &mut NoText), [PixelRect::new(199, 199, 211, 211)]);
    }

    #[test]
    fn clips_and_transforms_count() {
        let scene = |clip: f32, turn: f32| {
            let mut dl = DisplayList::new();
            dl.push_clip(Rect::new(0.0, 0.0, clip, 300.0), 0.0);
            dl.rect(Rect::new(10.0, 10.0, 200.0, 20.0), 0.0, Fill::Solid(0xFFFF_0000));
            dl.pop_clip();
            dl.push_transform([1.0, turn, 0.0, 1.0, 0.0, 100.0], false);
            dl.rect(Rect::new(10.0, 10.0, 20.0, 20.0), 0.0, Fill::Solid(0xFF00_00FF));
            dl.pop_transform();
            dl.rect(Rect::new(300.0, 250.0, 20.0, 20.0), 0.0, Fill::Solid(0xFF00_FF00));
            dl
        };
        let mut t = DamageTracker::new();
        t.update(&scene(100.0, 0.0), VIEW, &mut NoText);
        // a wider clip: the clipped rect is damaged, as far as a clip lets it show
        assert_eq!(t.update(&scene(150.0, 0.0), VIEW, &mut NoText), [PixelRect::new(9, 9, 151, 31)]);
        // a changed transform: the rect inside, at both places
        let d = t.update(&scene(150.0, 0.5), VIEW, &mut NoText).to_vec();
        assert_eq!(d.len(), 1);
        assert!(d[0].x0 <= 10 && d[0].y0 <= 110 && d[0].x1 >= 30 && d[0].y1 >= 145, "{d:?}");
        assert!(d[0].y1 < 250, "the last rect did not change: {d:?}");
    }

    #[test]
    fn nested_lists_are_walked_in_place() {
        let inner = std::sync::Arc::new(rects(3, None));
        let scene = |x: f32| {
            let mut dl = DisplayList::new();
            dl.rect(Rect::new(0.0, 100.0, 50.0, 50.0), 0.0, Fill::Solid(0xFF11_1111));
            dl.list(inner.clone(), (x, 0.0));
            dl
        };
        let mut t = DamageTracker::new();
        t.update(&scene(0.0), VIEW, &mut NoText);
        assert_eq!(t.items().len(), 4);
        assert!(t.update(&scene(0.0), VIEW, &mut NoText).is_empty());
        // the list moved: where it was and where it is, not the rect before it
        let d = t.update(&scene(5.0), VIEW, &mut NoText).to_vec();
        assert!(!d.is_empty());
        assert!(d.iter().all(|r| r.y1 <= 41), "{d:?}");
    }

    #[test]
    fn a_backdrop_changes_with_what_is_drawn_before_it_under_its_box() {
        use crate::effect::{FilterOp, filter};
        // rects: 0 is under the first backdrop, 1 is not under any, 2 is
        // drawn over the first backdrop, 3 is under the second one only
        let scene = |colors: [u32; 4], sigma: f32, extra: Option<Rect>| {
            let mut dl = DisplayList::new();
            if let Some(r) = extra {
                dl.rect(r, 0.0, Fill::Solid(0xFF55_5555));
            }
            dl.rect(Rect::new(30.0, 30.0, 20.0, 20.0), 0.0, Fill::Solid(colors[0]));
            dl.rect(Rect::new(300.0, 200.0, 20.0, 20.0), 0.0, Fill::Solid(colors[1]));
            dl.backdrop(Rect::new(20.0, 20.0, 100.0, 80.0), Radii::uniform(8.0), filter([FilterOp::Blur(sigma)]), Some(1));
            dl.rect(Rect::new(40.0, 40.0, 20.0, 20.0), 0.0, Fill::Solid(colors[2]));
            dl.rect(Rect::new(200.0, 110.0, 20.0, 20.0), 0.0, Fill::Solid(colors[3]));
            // the second backdrop sits over a corner of the first
            dl.backdrop(Rect::new(110.0, 90.0, 120.0, 60.0), Radii::ZERO, filter([FilterOp::Blur(2.0)]), Some(2));
            dl
        };
        let (a, b) = (0xFF00_8000, 0xFFFF_0000);
        let mut t = DamageTracker::new();
        let mut next = |list: DisplayList| {
            t.update(&list, VIEW, &mut NoText);
            (t.backdrop_changed(1), t.backdrop_changed(2), t.backdrop_changed(3))
        };
        assert_eq!(next(scene([a; 4], 4.0, None)), (Some(true), Some(true), None), "the first frame");
        assert_eq!(next(scene([a; 4], 4.0, None)), (Some(false), Some(false), None));
        // under the first: the second reads what the first wrote
        assert_eq!(next(scene([b, a, a, a], 4.0, None)), (Some(true), Some(true), None));
        // not under any box
        assert_eq!(next(scene([b, b, a, a], 4.0, None)), (Some(false), Some(false), None));
        // over the first, and not under the second
        assert_eq!(next(scene([b, b, b, a], 4.0, None)), (Some(false), Some(false), None));
        // under the second only
        assert_eq!(next(scene([b, b, b, b], 4.0, None)), (Some(false), Some(true), None));
        // the filter of the first
        assert_eq!(next(scene([b; 4], 5.0, None)), (Some(true), Some(true), None));
        // a command comes before all others: under no box, then under the second, then it goes
        assert_eq!(next(scene([b; 4], 5.0, Some(Rect::new(300.0, 10.0, 20.0, 20.0)))), (Some(false), Some(false), None));
        assert_eq!(next(scene([b; 4], 5.0, Some(Rect::new(150.0, 100.0, 20.0, 20.0)))), (Some(false), Some(true), None));
        assert_eq!(next(scene([b; 4], 5.0, None)), (Some(false), Some(true), None));
        assert_eq!(next(scene([b; 4], 5.0, None)), (Some(false), Some(false), None));
    }

    #[test]
    fn a_render_target_can_count_as_changed_in_every_frame() {
        use crate::effect::{FilterOp, filter};
        let target = std::sync::Arc::new(crate::Image::target("view", 64, 64));
        let scene = |in_layer: bool| {
            let mut dl = DisplayList::new();
            if in_layer {
                dl.push_layer(crate::effect::Layer::new(Rect::new(0.0, 0.0, 100.0, 100.0)));
            }
            dl.image(Rect::new(10.0, 10.0, 64.0, 64.0), target.clone());
            if in_layer {
                dl.pop_layer();
            }
            dl.backdrop(Rect::new(20.0, 20.0, 100.0, 80.0), Radii::ZERO, filter([FilterOp::Blur(4.0)]), Some(1));
            dl.backdrop(Rect::new(200.0, 20.0, 100.0, 80.0), Radii::ZERO, filter([FilterOp::Blur(4.0)]), Some(2));
            dl
        };
        let mut t = DamageTracker::new();
        t.update(&scene(false), VIEW, &mut NoText);
        assert!(t.update(&scene(false), VIEW, &mut NoText).is_empty(), "the CPU shows no target");
        t.set_targets_change(true);
        for in_layer in [false, false, true, true] {
            t.update(&scene(in_layer), VIEW, &mut NoText);
        }
        assert_eq!((t.backdrop_changed(1), t.backdrop_changed(2)), (Some(true), Some(false)));
    }

    #[test]
    fn many_small_changes_stay_a_few_boxes_that_do_not_overlap() {
        let mut seed = 0x1234_5678u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % most
        };
        let mut scene = |n: usize| {
            let mut dl = DisplayList::new();
            for _ in 0..n {
                dl.rect(Rect::new(next(380) as f32, next(280) as f32, 4.0 + next(12) as f32, 4.0 + next(12) as f32), 0.0, Fill::Solid(0xFF00_0000 | next(1 << 24)));
            }
            dl
        };
        let mut t = DamageTracker::new();
        t.update(&scene(40), VIEW, &mut NoText);
        for n in [40, 41, 39, 40, 12, 40] {
            let d = t.update(&scene(n), VIEW, &mut NoText).to_vec();
            assert!(!d.is_empty() && d.len() <= MAX_RECTS);
            for (i, a) in d.iter().enumerate() {
                assert!(!a.is_empty());
                assert!(d[i + 1..].iter().all(|b| !a.intersects(b)), "{d:?}");
            }
        }
    }
}
