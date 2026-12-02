//! Styled boxes and box shadows on the GPU (`Cmd::StyledBox`, `Cmd::BoxShadow`).
//!
//! Each is one instance ([`KIND_BOX`], [`KIND_BOX_SHADOW`]) drawn by the
//! fragment shader built with `EFFECTS`, the variant that effect layers use.
//! So the plain shader and the plain batches know nothing of them, and a
//! frame without such boxes costs what it did.
//!
//! The shape is evaluated per pixel in the shader, like a plain rectangle:
//! nothing is drawn on the CPU and nothing goes into the atlas. A box that
//! grows, or a gradient that moves, costs nothing extra.
//!
//! # Where the numbers are
//!
//! They do not fit an [`Instance`], so they sit in the clip table, like the
//! numbers of a layer: `Instance::uv[0]` is the index of the first entry
//! and `uv[1]` the flags. An entry is a `Clip` read as seven `vec4`
//! (`bounds`, `round`, `local`, `transform`, `rest`, `round_space`,
//! `round_rest`). `Instance::rect` is only the quad to draw.
//!
//! [`KIND_BOX`]:
//! - entry 0: the box, its radii across, its radii down, the border widths
//!   (top right bottom left), the gradient's two points (or centre and
//!   radii), the border styles (0 solid, 1 dashed, 2 dotted), and the
//!   number of stops in `round_rest.x`;
//! - with [`BOX_SIDE_COLORS`]: one entry with the four border colors
//!   (premultiplied). Without it the one border color is `border_color`;
//! - then the stops, five per entry: the premultiplied colors in `bounds`,
//!   `round`, `local`, `transform`, `round_space`, their positions in
//!   `rest` and `round_rest.x`.
//!
//! Stops in the clip table, not in a texture: no texture to make, upload
//! and bind, hard stops stay sharp at any size, and stops that animate are
//! a few new numbers in a buffer that is written every frame anyway.
//!
//! [`KIND_BOX_SHADOW`]: one entry: the blurred shape, its radii across and
//! down, the cut box, its radii across (`rest`) and down (`round_space`),
//! and the Gaussian's sigma in `round_rest.x`.
//!
//! # Batches
//!
//! Boxes that follow each other share one batch (they use no texture).
//! Plain instances after a box start a plain batch again: see
//! [`BOXES_TAKE_PLAIN`].

use super::{Batch, Builder, Clip, Effect, Instance, KIND_LOCAL, Space, device_box, device_rect};
use crate::styled::{BorderStyle, BoxFill, BoxShadow, Radii, ShadowCut, StyledBox, premultiplied, usable_stops};

/// A box with a radius per corner, a gradient and a border per side.
pub const KIND_BOX: u32 = 8;
/// A box shadow with a radius per corner, outside or inside.
pub const KIND_BOX_SHADOW: u32 = 9;

/// Flags of a [`KIND_BOX`] (`Instance::uv[1]`): the fill is `color0` (0), a
/// linear gradient (1) or a radial one (2).
pub const BOX_FILL_MASK: u16 = 3;
/// The gradient repeats.
pub const BOX_REPEAT: u16 = 4;
/// The entry after the first has a color per side.
pub const BOX_SIDE_COLORS: u16 = 8;
/// A side is dashed or dotted.
pub const BOX_PATTERN: u16 = 16;
/// The box has a border.
pub const BOX_BORDER: u16 = 32;
/// Flags of a [`KIND_BOX_SHADOW`]: an inset shadow, drawn inside the cut box.
pub const SHADOW_INSIDE: u16 = 1;
/// Nothing is drawn under the cut box.
pub const SHADOW_OUTSIDE: u16 = 2;

/// Plain instances that follow a box join its batch (fewer draw calls, but
/// the slower shader for them) or start a plain batch (off).
///
/// Off, by measurement on a Radeon 8060S: the modeler's frame drawn all
/// with the effects shader took 16% more GPU time at 1600x1000 (164 to 191
/// us) and 19% more at 3200x2000 (538 to 640 us). A draw call costs about
/// 0.25 us to record (66 of them: 16 us). So a group of boxes costs two
/// more draw calls, half a microsecond, and only its own pixels pay for
/// the larger shader.
const BOXES_TAKE_PLAIN: bool = false;

pub(super) const ZERO: Clip =
    Clip { bounds: [0.0; 4], round: [0.0; 4], local: [0.0; 4], transform: [0.0; 4], offset: [0.0; 2], radius: 0.0, transformed: 0.0, round_space: [0.0; 4], round_offset: [0.0; 2], perspective: [0.0; 2], cut: [0.0; 4] };

/// An entry with `rest` set from four numbers.
pub(super) fn with_rest(mut entry: Clip, rest: [f32; 4]) -> Clip {
    (entry.offset, entry.radius, entry.transformed) = ([rest[0], rest[1]], rest[2], rest[3]);
    entry
}

/// The four numbers `with_rest` put into an entry.
fn entry_rest(entry: &Clip) -> [f32; 4] {
    [entry.offset[0], entry.offset[1], entry.radius, entry.transformed]
}

/// A hole smaller than this many pixels is not worth three more quads.
const SHADOW_HOLE_AREA: f32 = 64.0 * 64.0;

/// The part of the quad `quad` of an outside shadow where the cut box
/// `cut` (radii across `rx` and down `ry`: top left, top right, bottom
/// right, bottom left) covers every pixel in full, so the shadow draws
/// nothing there: a box of whole pixels, a pixel inside the cut box and
/// clear of its round corners. `None`: there is none worth the quads.
fn shadow_hole(cut: &[f32; 4], rx: &[f32; 4], ry: &[f32; 4], quad: &[f32; 4]) -> Option<[f32; 4]> {
    let all = [cut, rx, ry, quad].iter().all(|v| v.iter().all(|n| n.is_finite()));
    if !all {
        return None;
    }
    let (top, bottom) = (ry[0].max(ry[1]).max(0.0), ry[2].max(ry[3]).max(0.0));
    let (left, right) = (rx[0].max(rx[3]).max(0.0), rx[1].max(rx[2]).max(0.0));
    // between the corners from top to bottom (all of the width), or from
    // left to right (all of the height): the larger one
    let rows = [cut[0] + 1.0, cut[1] + top + 1.0, cut[2] - 1.0, cut[3] - bottom - 1.0];
    let columns = [cut[0] + left + 1.0, cut[1] + 1.0, cut[2] - right - 1.0, cut[3] - 1.0];
    let area = |r: &[f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let hole = if area(&rows) >= area(&columns) { rows } else { columns };
    // whole pixels, inside the quad
    let hole = [hole[0].ceil().max(quad[0]), hole[1].ceil().max(quad[1]), hole[2].floor().min(quad[2]), hole[3].floor().min(quad[3])];
    (hole[2] > hole[0] && hole[3] > hole[1] && area(&hole) >= SHADOW_HOLE_AREA).then_some(hole)
}

/// The box that the commands after a shadow draw over it, when it hides
/// what is under its middle: the first command that is no shadow is a
/// rectangle or a styled box with an opaque fill. Returns its box in
/// device pixels and how far its corners and borders reach in.
fn box_over(next: &[crate::Cmd], off: (f32, f32), scale: f32) -> Option<([f32; 4], f32)> {
    use crate::{Cmd, Fill};
    let opaque = |c: u32| c >> 24 == 0xFF;
    match next.iter().find(|c| !matches!(c, Cmd::Shadow { .. } | Cmd::BoxShadow(_)))? {
        Cmd::Rect { rect, radius, fill } => {
            let hides = match *fill {
                Fill::Solid(c) => opaque(c),
                Fill::VerticalGradient(a, b) => opaque(a) && opaque(b),
            };
            hides.then(|| (device_rect(rect, off, scale), crate::cpu::clamp_radius(rect, *radius) * scale))
        }
        Cmd::StyledBox(b) => match b.fill {
            BoxFill::Solid(c) if opaque(c) => {
                let radius = b.radii.0.iter().flatten().fold(0.0f32, |m, r| m.max(*r));
                let border = b.widths().iter().fold(0.0f32, |m, w| m.max(*w));
                Some((device_rect(&b.rect, off, scale), (radius + border) * scale))
            }
            _ => None,
        },
        _ => None,
    }
}

/// For a plain shadow (`KIND_SHADOW`, quad `quad`) under a box that hides
/// its middle (`box_over`): how far the hole in the shadow is from the
/// left, top, right and bottom edge of the quad, in whole pixels. See
/// [`Builder::push_shadow`].
///
/// `clip` is the active clip (no transform). At its edge a pixel is partly
/// covered, the box over the shadow too, and the shadow shows through: so
/// the hole also stays inside the clip, and clear of its round corners.
pub(super) fn hole_under(next: &[crate::Cmd], off: (f32, f32), scale: f32, quad: &[f32; 4], clip: &Clip) -> Option<[u32; 4]> {
    let (mut cover, radius) = box_over(next, off, scale)?;
    cover = super::intersect(&cover, &clip.bounds);
    if clip.radius != 0.0 {
        // a rounded clip in other pixels than these (pushed under a transform): no hole
        if clip.radius < 0.0 || clip.round_space != [1.0, 0.0, 0.0, 1.0] || clip.round_offset != [0.0; 2] {
            return None;
        }
        let (r, k) = (clip.round, clip.radius);
        cover = super::intersect(&cover, &[r[0] + k, r[1] + k, r[2] - k, r[3] - k]);
    }
    let radii = [radius; 4];
    let hole = shadow_hole(&cover, &radii, &radii, quad)?;
    let insets = [hole[0] - quad[0], hole[1] - quad[1], quad[2] - hole[2], quad[3] - hole[3]].map(|v| v.ceil().max(1.0));
    let fits = insets[0] < 16384.0 && insets.iter().all(|v| *v < 65536.0);
    // (what the whole pixels took away must leave a hole)
    (fits && insets[0] + insets[2] < quad[2] - quad[0] && insets[1] + insets[3] < quad[3] - quad[1]).then(|| insets.map(|v| v as u32))
}

/// The quad the vertex shader draws for a plain shadow (`KIND_SHADOW`
/// without a transform): its `rect`, or the strip it is of
/// ([`Builder::push_shadow`]). The same rule as in shaders/ui.vert.
pub(super) fn shadow_quad(i: &Instance) -> [f32; 4] {
    let r = i.rect;
    if i.uv[0] == 0 {
        return r;
    }
    let (left, top) = ((i.uv[0] & 0x3FFF) as f32, i.uv[1] as f32);
    let (right, bottom) = ((i.border_color & 0xFFFF) as f32, (i.border_color >> 16) as f32);
    let hole = [r[0] + left, r[1] + top, r[2] - right, r[3] - bottom];
    match i.uv[0] >> 14 {
        0 => [r[0], r[1], r[2], hole[1]],
        1 => [r[0], hole[3], r[2], r[3]],
        2 => [r[0], hole[1], hole[0], hole[3]],
        _ => [hole[2], hole[1], r[2], hole[3]],
    }
}

impl Builder {
    /// Draw a shadow under its box as strips around a hole (on by
    /// default), or as one quad (`false`). The picture is the same; this
    /// is for comparing the two.
    pub fn set_shadow_holes(&mut self, on: bool) {
        if self.shadow_holes != on {
            self.shadow_holes = on;
            // (the kept instances were made the other way)
            self.keep.forget();
        }
    }

    /// A plain shadow whose middle is under an opaque box (`hole`: see
    /// `hole_under`), or any other (`None`: one quad).
    ///
    /// A card with a shadow is a quad as large as the card that runs the
    /// shadow's math for each pixel, and then the card is drawn over it.
    /// So such a shadow is four strips around a hole: four instances with
    /// the shadow's own numbers, and in the two fields a shadow does not
    /// use (`uv`, `border_color`) which strip it is and where the hole
    /// is. The vertex shader makes the strip's quad from them
    /// (shaders/ui.vert). The fragment shader sees the same numbers at the
    /// same pixels, so the picture is the same to the bit.
    pub(super) fn push_shadow(&mut self, instance: Instance, hole: Option<[u32; 4]>) {
        let Some([left, top, right, bottom]) = hole else {
            self.push(instance, None);
            return;
        };
        for strip in 0..4u32 {
            self.push(Instance { uv: [(left | strip << 14) as u16, top as u16], border_color: right | bottom << 16, ..instance }, None);
        }
    }

    /// `Cmd::StyledBox`. `off` moves it (logical pixels).
    #[inline(never)]
    pub(super) fn styled_box(&mut self, b: &StyledBox, off: (f32, f32), scale: f32) {
        let r = device_rect(&b.rect, off, scale);
        let (width, height) = (r[2] - r[0], r[3] - r[1]);
        if !(width > 0.0 && height > 0.0) {
            return;
        }
        let (rx, ry) = b.radii.scaled(scale).clamped(width, height).split();
        let widths = b.widths().map(|w| w * scale);
        let at = |p: (f32, f32)| ((p.0 + off.0) * scale, (p.1 + off.1) * scale);
        let mut flags = 0;
        let mut color0 = 0;
        let mut geometry = [0.0; 4];
        let mut stops = Vec::new();
        match &b.fill {
            BoxFill::None => {}
            BoxFill::Solid(c) => color0 = *c,
            BoxFill::Linear { from, to, stops: list, repeating } => {
                let (a, z) = (at(*from), at(*to));
                (flags, geometry, stops) = (1 | if *repeating { BOX_REPEAT } else { 0 }, [a.0, a.1, z.0, z.1], usable_stops(list));
            }
            BoxFill::Radial { center, radii, stops: list, repeating } => {
                let c = at(*center);
                (flags, geometry, stops) = (2 | if *repeating { BOX_REPEAT } else { 0 }, [c.0, c.1, radii.0 * scale, radii.1 * scale], usable_stops(list));
            }
        }
        let mut border_color = 0;
        let mut styles = [0.0; 4];
        let mut side_colors = None;
        if widths != [0.0; 4] {
            flags |= BOX_BORDER;
            match b.uniform_border() {
                Some((_, color)) => border_color = color,
                None => {
                    for (style, side) in styles.iter_mut().zip(&b.border) {
                        *style = match side.style {
                            BorderStyle::Dashed => 1.0,
                            BorderStyle::Dotted => 2.0,
                            _ => 0.0,
                        };
                    }
                    if styles != [0.0; 4] {
                        flags |= BOX_PATTERN;
                    }
                    let first = b.border.iter().zip(&widths).find(|(_, w)| **w > 0.0).map_or(0, |(s, _)| s.color);
                    if b.border.iter().zip(&widths).all(|(s, w)| *w <= 0.0 || s.color == first) {
                        border_color = first;
                    } else {
                        flags |= BOX_SIDE_COLORS;
                        side_colors = Some(b.border.map(|s| premultiplied(s.color)));
                    }
                }
            }
        }
        let entries = 1 + side_colors.is_some() as usize + stops.len().div_ceil(5);
        let index = self.clips.len();
        // the shaders pack the index into 16 bits: past that the box is left out
        if index + entries > u16::MAX as usize {
            return;
        }
        let mut first = with_rest(Clip { bounds: r, round: rx, local: ry, transform: widths, round_space: styles, ..ZERO }, geometry);
        first.round_offset = [stops.len() as f32, 0.0];
        let instance = Instance { rect: self.quad(r), color0, color1: color0, border_color, kind: KIND_BOX, uv: [index as u16, flags], ..Instance::default() };
        if !self.push_box(instance) {
            return;
        }
        self.clips.push(first);
        if let Some([top, right, bottom, left]) = side_colors {
            self.clips.push(Clip { bounds: top, round: right, local: bottom, transform: left, ..ZERO });
        }
        for five in stops.chunks(5) {
            let color = |i: usize| five.get(i).map_or([0.0; 4], |s| premultiplied(s.1));
            let place = |i: usize| five.get(i).map_or(0.0, |s| s.0);
            let mut entry = with_rest(Clip { bounds: color(0), round: color(1), local: color(2), transform: color(3), round_space: color(4), ..ZERO }, [place(0), place(1), place(2), place(3)]);
            entry.round_offset = [place(4), 0.0];
            self.clips.push(entry);
        }
    }

    /// `Cmd::BoxShadow`. `off` moves it (logical pixels).
    #[inline(never)]
    pub(super) fn box_shadow(&mut self, s: &BoxShadow, off: (f32, f32), scale: f32) {
        let shape = device_rect(&s.rect, off, scale);
        let fit = |r: &[f32; 4], radii: &Radii| radii.scaled(scale).clamped(r[2] - r[0], r[3] - r[1]).split();
        let (rx, ry) = fit(&shape, &s.radii);
        let sigma = crate::shadow::sigma(s.blur * scale);
        let reach = crate::shadow::reach(sigma);
        let mut area = [shape[0] - reach, shape[1] - reach, shape[2] + reach, shape[3] + reach];
        let mut flags = 0;
        let mut entry = Clip { bounds: shape, round: rx, local: ry, ..ZERO };
        if let ShadowCut::Inside { rect, radii } | ShadowCut::Outside { rect, radii } = &s.cut {
            let cut = device_rect(rect, off, scale);
            let (cut_rx, cut_ry) = fit(&cut, radii);
            entry = with_rest(Clip { transform: cut, round_space: cut_ry, ..entry }, cut_rx);
            if matches!(s.cut, ShadowCut::Inside { .. }) {
                (flags, area) = (SHADOW_INSIDE, cut);
            } else {
                flags = SHADOW_OUTSIDE;
            }
        }
        entry.round_offset = [sigma, 0.0];
        let index = self.clips.len();
        if index + 1 > u16::MAX as usize || !(area[2] > area[0] && area[3] > area[1]) {
            return;
        }
        let instance = Instance { rect: self.quad(area), color0: s.color, color1: s.color, kind: KIND_BOX_SHADOW, uv: [index as u16, flags], ..Instance::default() };
        // A shadow outside its box draws nothing under the box, but its
        // quad covers the box, and each pixel there runs the shadow's
        // math to get zero. With a large box the quad is four strips
        // around a hole. The same pixels get the same numbers: the shader
        // works from the pixel's place, not from the quad.
        if flags == SHADOW_OUTSIDE && self.shadow_holes && self.top().1 == Space::Device {
            let cut = entry.transform;
            if let Some(hole) = shadow_hole(&cut, &entry_rest(&entry), &entry.round_space, &instance.rect) {
                let q = instance.rect;
                let strips = [[q[0], q[1], q[2], hole[1]], [q[0], hole[3], q[2], q[3]], [q[0], hole[1], hole[0], hole[3]], [hole[2], hole[1], q[2], hole[3]]];
                let mut pushed = false;
                for rect in strips {
                    if rect[2] > rect[0] && rect[3] > rect[1] && self.push_box(Instance { rect, ..instance }) && !pushed {
                        self.clips.push(entry);
                        pushed = true;
                    }
                }
                return;
            }
        }
        if self.push_box(instance) {
            self.clips.push(entry);
        }
    }

    /// The quad for a shape with the box `r`. Without a transform it grows
    /// by half a pixel: a pixel can be partly covered with its center
    /// outside. With one the vertex shader grows it on screen.
    fn quad(&self, r: [f32; 4]) -> [f32; 4] {
        if self.top().1 == Space::Device { [r[0] - 0.5, r[1] - 0.5, r[2] + 0.5, r[3] + 0.5] } else { r }
    }

    /// Add a box instance (`rect` is its quad; the kind gets `KIND_LOCAL`
    /// inside a transform) unless the clip hides it. Boxes that follow
    /// each other share a batch. False: it was culled.
    fn push_box(&mut self, mut instance: Instance) -> bool {
        let (clip, space) = self.top();
        if space == Space::Hidden {
            return false;
        }
        if space != Space::Device {
            instance.kind |= KIND_LOCAL;
        }
        let entry = &self.clips[clip];
        let (b, transformed) = (entry.bounds, entry.transformed != 0.0);
        let r = if instance.kind & KIND_LOCAL == 0 { instance.rect } else { device_box(&instance.rect, entry) };
        let seen = [r[0].max(b[0]), r[1].max(b[1]), r[2].min(b[2]), r[3].min(b[3])];
        if !(seen[0] < seen[2] && seen[1] < seen[3]) {
            return false;
        }
        instance.clip = clip as u32;
        let first = self.instances.len() as u32;
        let boxes = Batch { effect: Effect::Over, ..Batch::empty(first, false) };
        let count = self.batches.len();
        // the batch of the boxes just before this one, when nothing came between
        let joins = |b: &Batch| b.effect == Effect::Over && !b.lcd && b.color_page == super::NO_PAGE && b.mask_page == super::NO_PAGE && b.first + b.count == first;
        if BOXES_TAKE_PLAIN {
            match self.batches.last_mut() {
                Some(last) if last.count == 0 => *last = boxes,
                Some(last) if last.effect == Effect::Over && !last.lcd => {}
                _ => self.batches.push(boxes),
            }
        } else if count >= 2 && self.batches[count - 1].count == 0 && joins(&self.batches[count - 2]) {
            self.batches.pop();
        } else {
            match self.batches.last_mut() {
                Some(last) if last.count == 0 => *last = boxes,
                _ => self.batches.push(boxes),
            }
        }
        let batch = self.batches.last_mut().expect("there is a batch");
        batch.count += 1;
        batch.transformed |= transformed;
        batch.bounds = super::grown(&batch.bounds, &seen);
        self.instances.push(instance);
        if !BOXES_TAKE_PLAIN {
            // what comes next is plain again
            self.batches.push(Batch::empty(first + 1, false));
        }
        true
    }
}
