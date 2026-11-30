//! Strokes as pieces the shader draws ([`KIND_LINE`]), with no sprite.
//!
//! A stroke of one color whose path is made of lines and curves is cut
//! into straight pieces (`crate::lines`). Each piece is one instance,
//! drawn by the fragment shader built with `EFFECTS` (like a styled box),
//! from the distance of the pixel to the stroke. Nothing is drawn on the
//! CPU and nothing goes into the atlas, so a line that changes in every
//! frame (a live chart, a wire being dragged) costs only its instances.
//!
//! # The instance
//!
//! - `rect`: the box of the piece's center line. Flags `LINE_AX` and
//!   `LINE_AY` say which of its corners is the start `a` (the end `b` is
//!   the corner across). The vertex shader makes a quad along the piece.
//! - `radius`: half the width; `border_width`: the miter limit.
//! - `color0`: the color (its alpha times the width for lines under a pixel).
//! - `color1` and `border_color`: the offsets from `a` to the point
//!   before it and from `b` to the point after it (`lines::encode_offset`).
//! - `uv[1]`: the flags (`lines::LINE_*`).
//!
//! All of it is in the instance, so kept instances and the damage need
//! nothing more than for a rectangle (only the reach: see [`line_margin`]).
//!
//! # When
//!
//! Only for a volatile path (`Path::set_volatile`: one that changes often,
//! like a live chart, a canvas drawing that is set again, a wire being
//! dragged): a path that stays is drawn once into the atlas and is then
//! one instance in the batch of the other sprites, which is cheaper. And
//! only without a transform (a transform that only moves is none), with a
//! path transform that keeps angles (turns, moves, scales the same both
//! ways), without dashes, with at most
//! [`MAX_PIECES`](crate::lines::MAX_PIECES) pieces, and with an opaque
//! color or lines that cannot cross (see `lines.rs`). Everything
//! else is drawn as before.

use super::{Batch, Builder, Effect, Instance};
use crate::lines::{self, LineStyle};
use crate::{Path, StrokeStyle, Transform};

/// A piece of a stroke (see the module).
pub const KIND_LINE: u32 = 10;

/// How far outside its `rect` a line instance can draw, in device pixels.
pub(super) fn line_margin(i: &Instance) -> f32 {
    // the quad lies along the piece: at a slant its corners reach further
    (lines::reach(i.radius, i.uv[1], i.border_width) + 2.0) * std::f32::consts::SQRT_2
}

impl Builder {
    /// Add the stroke of `path` as line pieces. False: it cannot be drawn
    /// that way (nothing was added).
    #[inline(never)]
    pub(super) fn push_lines(&mut self, path: &Path, device: &Transform, style: &StrokeStyle, color: u32, visible: &[f32; 4]) -> bool {
        if !self.lines || !path.is_volatile() || !style.dash.is_empty() || !(style.width > 0.0 && style.width.is_finite()) {
            return false;
        }
        // a transform that keeps angles: the width scales by one number
        let [a, b, c, d, ..] = *device;
        let (sx, sy) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
        if sx.is_nan() || sx <= 0.0 || (sx - sy).abs() > sx * 1e-4 || (a * c + b * d).abs() > sx * sy * 1e-4 {
            return false;
        }
        let line = LineStyle::new(style.width * sx, style.join, style.cap, style.miter_limit);
        let mut poly = std::mem::take(&mut self.polylines);
        let reach = if style.join == crate::LineJoin::Miter { line.half_width * line.miter_limit } else { line.half_width } + 1.0;
        let ok = poly.from_path(&path.verbs, device)
            && poly.pieces() <= lines::MAX_PIECES
            // a translucent line that may cross itself (or another line of
            // the path) would be darker there
            && (color >> 24 == 255 || poly.cannot_overlap(reach));
        if ok {
            let color = crate::with_opacity(color, line.alpha);
            self.open_lines();
            let clip = self.top().0 as u32;
            poly.each_piece(&line, |piece| {
                let r = piece.rect();
                let (prev, next) = piece.offsets();
                let instance = Instance {
                    rect: r,
                    radius: line.half_width,
                    border_width: line.miter_limit,
                    color0: color,
                    color1: prev,
                    border_color: next,
                    clip,
                    kind: KIND_LINE,
                    uv: [0, piece.flags],
                };
                let e = line_margin(&instance);
                let seen = [(r[0] - e).max(visible[0]), (r[1] - e).max(visible[1]), (r[2] + e).min(visible[2]), (r[3] + e).min(visible[3])];
                if seen[0] < seen[2] && seen[1] < seen[3] {
                    let batch = self.batches.last_mut().expect("there is a batch");
                    batch.count += 1;
                    batch.bounds = super::grown(&batch.bounds, &seen);
                    self.instances.push(instance);
                }
            });
            self.close_lines();
        }
        self.polylines = poly;
        ok
    }

    /// Make the last batch the one line pieces go into: the batch of boxes
    /// or lines just before (when nothing came between), or a new one.
    fn open_lines(&mut self) {
        let first = self.instances.len() as u32;
        let shapes = Batch { effect: Effect::Over, ..Batch::empty(first, false) };
        let count = self.batches.len();
        let joins = |b: &Batch| b.effect == Effect::Over && !b.lcd && b.color_page == super::NO_PAGE && b.mask_page == super::NO_PAGE && b.first + b.count == first;
        if count >= 2 && self.batches[count - 1].count == 0 && joins(&self.batches[count - 2]) {
            self.batches.pop();
        } else {
            match self.batches.last_mut() {
                Some(last) if last.count == 0 => *last = shapes,
                _ => self.batches.push(shapes),
            }
        }
    }

    /// After the pieces: what comes next is plain again (as after a box).
    fn close_lines(&mut self) {
        let end = self.instances.len() as u32;
        if self.batches.last().is_some_and(|b| b.count == 0) {
            // no piece showed: an empty batch of shapes is a plain one
            let n = self.batches.len();
            self.batches[n - 1] = Batch::empty(end, false);
            return;
        }
        self.batches.push(Batch::empty(end, false));
    }
}
