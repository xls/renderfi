//! Boxes with the whole CSS look: a radius per corner (also elliptical),
//! gradient fills with many stops, a border per side (solid, dashed or
//! dotted), and box shadows outside and inside (`inset`).
//!
//! These are the types of [`Cmd::StyledBox`](crate::Cmd::StyledBox) and
//! [`Cmd::BoxShadow`](crate::Cmd::BoxShadow), and the geometry both
//! renderers share, so the CPU and the GPU draw the same shapes. All values
//! are plain numbers: a transition blends them field by field
//! ([`Radii::mix`], colors, widths, stop positions).
//!
//! A box that needs none of this (one circular radius, one solid border, a
//! plain fill) is drawn with `Cmd::Rect` and `Cmd::Border`:
//! [`DisplayList::styled_box`](crate::DisplayList::styled_box) picks.

use crate::Rect;
use std::sync::Arc;

/// The corner radii of a box: top left, top right, bottom right, bottom
/// left. Each is (across, down): two different numbers make the corner a
/// quarter of an ellipse.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Radii(pub [[f32; 2]; 4]);

impl Radii {
    pub const ZERO: Radii = Radii([[0.0; 2]; 4]);

    /// The same circular radius on every corner.
    pub fn uniform(r: f32) -> Radii {
        Radii([[r, r]; 4])
    }

    /// The radius, when all corners are the same circle.
    pub fn as_uniform(&self) -> Option<f32> {
        let r = self.0[0][0];
        self.0.iter().all(|c| c[0] == r && c[1] == r).then_some(r)
    }

    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|c| c[0] <= 0.0 || c[1] <= 0.0)
    }

    /// The radii as they are used for a box `width x height`: none below 0,
    /// and all made smaller by one factor when two of them do not fit on a
    /// side (the CSS rule). A corner with one radius of 0 is square.
    pub fn clamped(&self, width: f32, height: f32) -> Radii {
        let mut r = self.0.map(|c| if c[0] > 0.0 && c[1] > 0.0 { c } else { [0.0, 0.0] });
        let mut f = 1.0f32;
        let mut fit = |sum: f32, room: f32| {
            if sum > room && sum > 0.0 {
                f = f.min(room.max(0.0) / sum);
            }
        };
        fit(r[0][0] + r[1][0], width);
        fit(r[3][0] + r[2][0], width);
        fit(r[0][1] + r[3][1], height);
        fit(r[1][1] + r[2][1], height);
        if f < 1.0 {
            r = r.map(|c| [c[0] * f, c[1] * f]);
        }
        Radii(r)
    }

    /// The radii of the shape `widths` (top, right, bottom, left) inside
    /// this one: the inner edge of a border.
    pub fn inset(&self, widths: [f32; 4]) -> Radii {
        let [t, r, b, l] = widths;
        let c = self.0;
        let cut = |c: [f32; 2], x: f32, y: f32| {
            let v = [c[0] - x, c[1] - y];
            if v[0] > 0.0 && v[1] > 0.0 { v } else { [0.0, 0.0] }
        };
        Radii([cut(c[0], l, t), cut(c[1], r, t), cut(c[2], r, b), cut(c[3], l, b)])
    }

    /// The radii of the shape `by` further out (an outline, a shadow's
    /// spread). A square corner stays square.
    pub fn grown(&self, by: f32) -> Radii {
        Radii(self.0.map(|c| if c[0] > 0.0 && c[1] > 0.0 { [(c[0] + by).max(0.0), (c[1] + by).max(0.0)] } else { [0.0, 0.0] }))
    }

    pub fn scaled(&self, s: f32) -> Radii {
        Radii(self.0.map(|c| [c[0] * s, c[1] * s]))
    }

    /// Between `self` (t = 0) and `to` (t = 1).
    pub fn mix(&self, to: &Radii, t: f32) -> Radii {
        let mut out = self.0;
        for (o, b) in out.iter_mut().zip(&to.0) {
            *o = [o[0] + (b[0] - o[0]) * t, o[1] + (b[1] - o[1]) * t];
        }
        Radii(out)
    }

    /// The across radii and the down radii, each top left, top right,
    /// bottom right, bottom left: how the shaders get them.
    pub fn split(&self) -> ([f32; 4], [f32; 4]) {
        (self.0.map(|c| c[0]), self.0.map(|c| c[1]))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BorderStyle {
    /// Not drawn: the side has no width.
    None,
    #[default]
    Solid,
    /// Dashes two widths long with one width between, fitted so the side
    /// starts and ends with a whole dash.
    Dashed,
    /// Round dots one width across, fitted so a dot sits in each end.
    Dotted,
}

/// One side of a border.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct BorderSide {
    pub width: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
    pub style: BorderStyle,
}

impl BorderSide {
    pub const NONE: BorderSide = BorderSide { width: 0.0, color: 0, style: BorderStyle::None };

    pub fn solid(width: f32, color: u32) -> BorderSide {
        BorderSide { width, color, style: BorderStyle::Solid }
    }

    /// The width that is drawn: 0 for a side that does not show.
    pub fn shown_width(&self) -> f32 {
        if self.style == BorderStyle::None || self.color >> 24 == 0 { 0.0 } else { self.width.max(0.0) }
    }
}

/// Color stops of a gradient: (position, straight alpha 0xAARRGGBB), the
/// positions from 0 to 1 and never going down. Colors between two stops are
/// blended with premultiplied alpha, as CSS does.
pub type Stops = Arc<[(f32, u32)]>;

/// Most stops a gradient is drawn with. More are thinned out.
pub const MAX_STOPS: usize = 20;

/// What fills a box. Points are in the coordinates of the box's `rect`
/// (the list's logical pixels), not relative to it.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum BoxFill {
    #[default]
    None,
    /// Straight alpha 0xAARRGGBB.
    Solid(u32),
    /// Position 0 is at `from`, position 1 at `to`. `repeating`: the stops
    /// repeat before and after (else the first and last color go on).
    Linear { from: (f32, f32), to: (f32, f32), stops: Stops, repeating: bool },
    /// Position 0 is at `center`, position 1 on the ellipse with `radii`
    /// (across, down) around it.
    Radial { center: (f32, f32), radii: (f32, f32), stops: Stops, repeating: bool },
}

impl BoxFill {
    /// CSS `linear-gradient(<angle>, ...)` over `rect`: 0 degrees points up,
    /// 90 to the right. The line goes through the middle of the box and is
    /// as long as CSS says (the corners get the first and last color).
    pub fn linear_css(rect: &Rect, degrees: f32, stops: Stops, repeating: bool) -> BoxFill {
        let a = degrees.to_radians();
        let (dx, dy) = (a.sin(), -a.cos());
        let half = (rect.width * dx.abs() + rect.height * dy.abs()) * 0.5;
        let (cx, cy) = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
        BoxFill::Linear { from: (cx - dx * half, cy - dy * half), to: (cx + dx * half, cy + dy * half), stops, repeating }
    }

    /// False when nothing of the fill can be seen.
    pub fn is_visible(&self) -> bool {
        match self {
            BoxFill::None => false,
            BoxFill::Solid(c) => c >> 24 != 0,
            BoxFill::Linear { stops, .. } | BoxFill::Radial { stops, .. } => stops.iter().any(|(_, c)| c >> 24 != 0),
        }
    }

    pub(crate) fn move_by(&mut self, dx: f32, dy: f32) {
        match self {
            BoxFill::Linear { from, to, .. } => {
                *from = (from.0 + dx, from.1 + dy);
                *to = (to.0 + dx, to.1 + dy);
            }
            BoxFill::Radial { center, .. } => *center = (center.0 + dx, center.1 + dy),
            BoxFill::None | BoxFill::Solid(_) => {}
        }
    }
}

/// The stops as both renderers use them: positions that never go down, at
/// most [`MAX_STOPS`] (the first and the last always stay), never empty.
pub fn usable_stops(stops: &[(f32, u32)]) -> Vec<(f32, u32)> {
    let n = stops.len();
    let mut out: Vec<(f32, u32)> = Vec::with_capacity(n.min(MAX_STOPS));
    let mut add = |(at, color): (f32, u32)| {
        let at = if at.is_finite() { at } else { 0.0 };
        let at = out.last().map_or(at, |l: &(f32, u32)| at.max(l.0));
        out.push((at, color));
    };
    if n <= MAX_STOPS {
        stops.iter().copied().for_each(&mut add);
    } else {
        // too many: evenly spread ones, with both ends
        (0..MAX_STOPS).map(|j| stops[j * (n - 1) / (MAX_STOPS - 1)]).for_each(&mut add);
    }
    if out.is_empty() {
        out.push((0.0, 0));
    }
    out
}

/// Premultiplied r g b a (0..1) of a straight alpha 0xAARRGGBB color.
pub fn premultiplied(color: u32) -> [f32; 4] {
    let ch = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    let a = ch(24);
    [ch(16) * a, ch(8) * a, ch(0) * a, a]
}

/// The color of a gradient at position `t`: premultiplied r g b a. This is
/// the definition (the GPU shader does the same steps).
pub fn gradient_at(stops: &[(f32, u32)], repeating: bool, mut t: f32) -> [f32; 4] {
    let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
    if repeating && last > first {
        t = first + (t - first).rem_euclid(last - first);
    }
    let mut c0 = premultiplied(stops[0].1);
    let mut o0 = first;
    if t <= o0 {
        return c0;
    }
    for &(o1, color) in &stops[1..] {
        let c1 = premultiplied(color);
        if t <= o1 {
            let k = (t - o0) / (o1 - o0).max(1e-6);
            return [0, 1, 2, 3].map(|i| c0[i] + (c1[i] - c0[i]) * k);
        }
        (c0, o0) = (c1, o1);
    }
    c0
}

/// A box with the whole CSS look. See the module text.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct StyledBox {
    /// The border box.
    pub rect: Rect,
    pub radii: Radii,
    /// Fills the border box (the border is drawn over it).
    pub fill: BoxFill,
    /// Top, right, bottom, left. Where two sides meet, the join runs from
    /// the outer corner to the inner corner.
    pub border: [BorderSide; 4],
}

impl StyledBox {
    pub fn new(rect: Rect) -> StyledBox {
        StyledBox { rect, ..StyledBox::default() }
    }

    /// CSS `outline`: a ring `width` wide that starts `offset` outside the
    /// border box `rect` and follows its corners.
    pub fn outline(rect: Rect, radii: Radii, width: f32, offset: f32, style: BorderStyle, color: u32) -> StyledBox {
        let grow = offset + width;
        let rect = Rect::new(rect.x - grow, rect.y - grow, rect.width + 2.0 * grow, rect.height + 2.0 * grow);
        StyledBox { rect, radii: radii.grown(grow), fill: BoxFill::None, border: [BorderSide { width, color, style }; 4] }
    }

    /// The border widths that are drawn (top, right, bottom, left): 0 for a
    /// side that does not show, and never more than the box has room for.
    pub fn widths(&self) -> [f32; 4] {
        let mut w = self.border.map(|s| s.shown_width());
        let (across, down) = (w[1] + w[3], w[0] + w[2]);
        if across > self.rect.width && across > 0.0 {
            let f = self.rect.width.max(0.0) / across;
            (w[1], w[3]) = (w[1] * f, w[3] * f);
        }
        if down > self.rect.height && down > 0.0 {
            let f = self.rect.height.max(0.0) / down;
            (w[0], w[2]) = (w[0] * f, w[2] * f);
        }
        w
    }

    /// The border as one width and color, when all sides that show are the
    /// same solid one. `Some((0.0, 0))` for no border.
    pub fn uniform_border(&self) -> Option<(f32, u32)> {
        let w = self.widths();
        if w == [0.0; 4] {
            return Some((0.0, 0));
        }
        let first = self.border[0];
        let same = self.border.iter().zip(&w).all(|(s, shown)| *shown == w[0] && s.color == first.color && s.style == BorderStyle::Solid);
        same.then_some((w[0], first.color))
    }

    pub fn is_visible(&self) -> bool {
        !self.rect.is_empty() && (self.fill.is_visible() || self.widths() != [0.0; 4])
    }

    pub(crate) fn move_by(&mut self, dx: f32, dy: f32) {
        self.rect.x += dx;
        self.rect.y += dy;
        self.fill.move_by(dx, dy);
    }
}

/// The period of the dashes on a side `length` long and `width` wide: a
/// dash is two thirds of it. The side starts and ends with a whole dash.
pub fn dash_period(length: f32, width: f32) -> f32 {
    let n = ((length / width.max(1e-6) + 1.0) / 3.0 + 0.51).floor().max(1.0);
    length / (n - 1.0 / 3.0)
}

/// The dots on a side `length` long and `width` wide: (how many, the
/// middle of the first one, the step to the next).
pub fn dot_places(length: f32, width: f32) -> (f32, f32, f32) {
    let n = (length / (2.0 * width.max(1e-6)) + 0.51).floor().max(1.0);
    if n < 2.0 { (1.0, length * 0.5, length.max(1.0)) } else { (n, width * 0.5, (length - width) / (n - 1.0)) }
}

/// What part of a shadow is not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ShadowCut {
    /// The whole blurred shape is drawn.
    #[default]
    None,
    /// CSS `box-shadow: inset`: the shadow is what is *not* in the blurred
    /// shape, and only inside this box (the padding box) is it drawn.
    Inside { rect: Rect, radii: Radii },
    /// An outer shadow as CSS draws it: nothing under this box (the border box).
    Outside { rect: Rect, radii: Radii },
}

/// A blurred box shadow with a radius per corner (CSS `box-shadow`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct BoxShadow {
    /// The shape that is blurred, offset and spread applied.
    pub rect: Rect,
    pub radii: Radii,
    /// The CSS blur radius (twice the Gaussian's standard deviation).
    pub blur: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
    pub cut: ShadowCut,
}

impl BoxShadow {
    /// CSS `box-shadow: dx dy blur spread color` of the border box `rect`.
    pub fn outer(rect: Rect, radii: Radii, dx: f32, dy: f32, blur: f32, spread: f32, color: u32) -> BoxShadow {
        let shape = Rect::new(rect.x + dx - spread, rect.y + dy - spread, rect.width + 2.0 * spread, rect.height + 2.0 * spread);
        BoxShadow { rect: shape, radii: radii.grown(spread), blur, color, cut: ShadowCut::Outside { rect, radii } }
    }

    /// CSS `box-shadow: inset dx dy blur spread color`. `rect` and `radii`
    /// are the padding box (the inner edge of the border).
    pub fn inset(rect: Rect, radii: Radii, dx: f32, dy: f32, blur: f32, spread: f32, color: u32) -> BoxShadow {
        let shape = Rect::new(rect.x + dx + spread, rect.y + dy + spread, rect.width - 2.0 * spread, rect.height - 2.0 * spread);
        BoxShadow { rect: shape, radii: radii.grown(-spread), blur, color, cut: ShadowCut::Inside { rect, radii } }
    }

    /// The box that holds every pixel the shadow can change.
    pub fn reach(&self) -> Rect {
        match self.cut {
            ShadowCut::Inside { rect, .. } => rect,
            _ => {
                let grow = crate::shadow::reach(crate::shadow::sigma(self.blur));
                Rect::new(self.rect.x - grow, self.rect.y - grow, self.rect.width + 2.0 * grow, self.rect.height + 2.0 * grow)
            }
        }
    }

    pub(crate) fn move_by(&mut self, dx: f32, dy: f32) {
        self.rect.x += dx;
        self.rect.y += dy;
        if let ShadowCut::Inside { rect, .. } | ShadowCut::Outside { rect, .. } = &mut self.cut {
            rect.x += dx;
            rect.y += dy;
        }
    }
}

// ---- the shapes as numbers (the shaders do the same steps) ----------------------

/// Part of a pixel inside a half plane: `n` is the edge's unit normal (both
/// parts made positive) and `inside` the distance from the pixel center to
/// the edge. The same as `half_plane_coverage` in shaders/ui.frag.
fn half_plane(n: (f32, f32), inside: f32) -> f32 {
    let (a, b) = (n.0.abs().max(n.1.abs()), n.0.abs().min(n.1.abs()));
    let d = inside.abs();
    if d <= 0.5 * (a - b) {
        return 0.5 + inside / a;
    }
    let t = (0.5 * (a + b) - d).max(0.0);
    let corner = t * t / (2.0 * a * b.max(1e-6));
    if inside > 0.0 { 1.0 - corner } else { corner }
}

fn slab(half_size: f32, d: f32) -> f32 {
    (half_plane((1.0, 0.0), half_size - d) + half_plane((1.0, 0.0), half_size + d) - 1.0).max(0.0)
}

/// Part of the pixel with its center at (px, py) that is inside the box
/// `rect` (x0, y0, x1, y1) with the corner radii `radii` (device pixels).
/// The same as `radii_coverage` in shaders/ui.frag without a transform.
pub fn coverage(px: f32, py: f32, rect: [f32; 4], radii: &Radii) -> f32 {
    let half = ((rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return 0.0;
    }
    let d = (px - (rect[0] + rect[2]) * 0.5, py - (rect[1] + rect[3]) * 0.5);
    let inside_box = slab(half.0, d.0) * slab(half.1, d.1);
    for (i, rad) in radii.0.iter().enumerate() {
        // which way the corner points, and the pixel seen from the center of its ellipse
        let dir = (if i == 1 || i == 2 { 1.0 } else { -1.0 }, if i >= 2 { 1.0 } else { -1.0 });
        let corner = (if dir.0 > 0.0 { rect[2] } else { rect[0] }, if dir.1 > 0.0 { rect[3] } else { rect[1] });
        let c = ((px - corner.0) * dir.0 + rad[0], (py - corner.1) * dir.1 + rad[1]);
        if rad[0] > 0.0 && rad[1] > 0.0 && c.0 > 0.0 && c.1 > 0.0 {
            let k = (c.0 / rad[0], c.1 / rad[1]);
            let g = (k.0 / rad[0], k.1 / rad[1]);
            let len = k.0.hypot(k.1);
            let glen = g.0.hypot(g.1);
            let dist = (len - 1.0) * len / glen;
            return inside_box.min(half_plane((g.0 / glen, g.1 / glen), -dist));
        }
    }
    inside_box
}

/// How far a blurred box reaches to one side in the row `top` below its
/// top edge and `bottom` above its bottom edge. `above` and `below` are the
/// radii of that side's upper and lower corner.
fn reach_of(top: f32, bottom: f32, half_width: f32, above: [f32; 2], below: [f32; 2]) -> f32 {
    let (rad, into) = if above[0] > 0.0 && above[1] > 0.0 && top < above[1] {
        (above, top)
    } else if below[0] > 0.0 && below[1] > 0.0 && bottom < below[1] {
        (below, bottom)
    } else {
        return half_width;
    };
    let delta = (rad[1] - into) / rad[1];
    half_width - rad[0] + rad[0] * (1.0 - delta * delta).max(0.0).sqrt()
}

/// One row of the blurred box at height `y` from the middle, seen from `x`.
fn shadow_row(x: f32, y: f32, sigma: f32, half: (f32, f32), radii: &Radii) -> f32 {
    let (top, bottom) = (half.1 + y, half.1 - y);
    let left = reach_of(top, bottom, half.0, radii.0[0], radii.0[3]);
    let right = reach_of(top, bottom, half.0, radii.0[1], radii.0[2]);
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    0.5 * crate::shadow::erf((x + left) * k) - 0.5 * crate::shadow::erf((x - right) * k)
}

/// How dark the blurred box `rect` (x0, y0, x1, y1) is at the pixel center
/// (px, py), 0 to 1: the method of `shadow::alpha` for a radius per corner.
/// `radii` must fit the box (`Radii::clamped`).
pub fn shadow_alpha(px: f32, py: f32, rect: [f32; 4], radii: &Radii, sigma: f32) -> f32 {
    if sigma < 0.01 {
        return coverage(px, py, rect, radii);
    }
    let half = ((rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return 0.0;
    }
    let (x, y) = (px - (rect[0] + rect[2]) * 0.5, py - (rect[1] + rect[3]) * 0.5);
    let (low, high) = (y - half.1, y + half.1);
    // (max then min, not clamp: a box with a size that is not finite has NaN bounds)
    let start = (-3.0 * sigma).max(low).min(high);
    let end = (3.0 * sigma).max(low).min(high);
    let step = (end - start) / 4.0;
    let mut t = start + step * 0.5;
    let mut value = 0.0;
    for _ in 0..4 {
        value += shadow_row(x, y - t, sigma, half, radii) * crate::shadow::gaussian(t, sigma) * step;
        t += step;
    }
    value.clamp(0.0, 1.0)
}

/// The alpha (0 to 1, before the color's own alpha) of a box shadow at a
/// pixel center. Everything is in device pixels; the radii must be clamped.
pub fn box_shadow_alpha(px: f32, py: f32, rect: [f32; 4], radii: &Radii, sigma: f32, cut: Option<(bool, [f32; 4], Radii)>) -> f32 {
    let a = shadow_alpha(px, py, rect, radii, sigma);
    match cut {
        None => a,
        Some((true, r, radii)) => (1.0 - a) * coverage(px, py, r, &radii),
        Some((false, r, radii)) => a * (1.0 - coverage(px, py, r, &radii)),
    }
}

/// The alpha of every pixel of a box shadow's picture, `w x h` pixels (what
/// the CPU renderer draws as an image): the same numbers, to the bit, as
/// [`box_shadow_alpha`] at each pixel's center, with less work, like
/// `shadow::alphas` for a plain shadow.
///
/// - The rows between the corners and the blur of the top and bottom
///   edges are one row when the cut is the same in them too (no cut, all
///   outside it, or between its corners): it is worked out once and copied.
/// - In a row, the pixels far inside the left and right edges all have one
///   shadow value: there the two `erf` of each of the four samples are
///   exactly 1 and -1.
/// - The cut's coverage is exactly 0 outside its box and exactly 1 inside
///   it between its corners, and between the columns of its corners it is
///   one number for a row.
///
/// So the work is about the borders of the two shapes, not the area.
pub fn box_shadow_alphas(w: u32, h: u32, rect: [f32; 4], radii: &Radii, sigma: f32, cut: Option<(bool, [f32; 4], Radii)>) -> Vec<f32> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0.0f32; w * h];
    let half = ((rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5);
    let finite = |r: &[f32; 4], c: &Radii| r.iter().chain(c.0.iter().flatten()).all(|v| v.is_finite());
    let numbers = finite(&rect, radii) && cut.is_none_or(|(_, r, c)| finite(&r, &c));
    // (as in `shadow_alpha`: the box must have a size and the blur must be one)
    if !(half.0 > 0.0 && half.1 > 0.0 && sigma >= 0.01 && sigma.is_finite() && numbers) {
        for y in 0..h {
            for x in 0..w {
                out[y * w + x] = box_shadow_alpha(x as f32 + 0.5, y as f32 + 0.5, rect, radii, sigma, cut);
            }
        }
        return out;
    }
    let center = ((rect[0] + rect[2]) * 0.5, (rect[1] + rect[3]) * 0.5);
    // the largest radius of two corners, across (0) or down (1)
    let largest = |c: &Radii, a: usize, b: usize, axis: usize| c.0[a][axis].max(c.0[b][axis]);
    // A row whose four samples all see the straight part of the left and
    // right edges, with all of the blur inside the box from top to bottom
    // (half a pixel of room for the rounding of the numbers).
    let same_row = |y: usize| {
        let d = y as f32 + 0.5 - center.1;
        half.1 + d - 3.0 * sigma >= largest(radii, 0, 1, 1) + 0.5 && half.1 - d - 3.0 * sigma >= largest(radii, 3, 2, 1) + 0.5
    };
    // A pixel this far inside both edges, whatever their corners take
    // away: the arguments of `erf` are 6 and more, where it is exactly 1.
    let flat = |x: usize| {
        let d = x as f32 + 0.5 - center.0;
        half.0 - largest(radii, 0, 3, 0) + d >= 8.6 * sigma + 0.5 && half.0 - largest(radii, 1, 2, 0) - d >= 8.6 * sigma + 0.5
    };
    let (first_flat, last_flat) = ((0..w).find(|&x| flat(x)).unwrap_or(w), (0..w).rev().find(|&x| flat(x)).unwrap_or(0));
    // The cut along one axis (0: across, 1: down), at the pixel center
    // `p`. 0: outside the cut's box, the coverage is 0. 1: inside it and
    // not next to a corner. 2: at an edge or next to a corner.
    let cut_part = |p: f32, axis: usize| -> u8 {
        let Some((_, r, c)) = &cut else { return 1 };
        let (lo, hi) = (r[axis], r[axis + 2]);
        let (half, d) = ((hi - lo) * 0.5, (p - (lo + hi) * 0.5).abs());
        // (a cut without a size covers nothing)
        if (r[2] - r[0]) * 0.5 <= 0.0 || (r[3] - r[1]) * 0.5 <= 0.0 || d - half >= 0.51 {
            return 0;
        }
        // (corners 0 and 1 are at the top, 0 and 3 at the left)
        let (first, last) = if axis == 0 { (largest(c, 0, 3, 0), largest(c, 1, 2, 0)) } else { (largest(c, 0, 1, 1), largest(c, 3, 2, 1)) };
        if half - d >= 0.51 && p - lo >= first + 0.01 && hi - p >= last + 0.01 { 1 } else { 2 }
    };
    let columns: Vec<u8> = (0..w).map(|x| cut_part(x as f32 + 0.5, 0)).collect();
    // the first row of each kind that others are copies of (by the cut's part)
    let mut copied: [Option<usize>; 2] = [None; 2];
    for y in 0..h {
        let (row, py) = (y * w, y as f32 + 0.5);
        let part = cut_part(py, 1);
        if part < 2 && same_row(y) {
            if let Some(from) = copied[part as usize] {
                out.copy_within(from * w..from * w + w, row);
                continue;
            }
            copied[part as usize] = Some(y);
        }
        // (worked out at the first pixel that needs them)
        let (mut flat_alpha, mut between) = (None, None);
        for x in 0..w {
            let px = x as f32 + 0.5;
            let a = if x >= first_flat && x <= last_flat { *flat_alpha.get_or_insert_with(|| shadow_alpha(px, py, rect, radii, sigma)) } else { shadow_alpha(px, py, rect, radii, sigma) };
            out[row + x] = match &cut {
                None => a,
                Some((inside, r, c)) => {
                    let covered = match (part, columns[x]) {
                        (0, _) | (_, 0) => 0.0,
                        (1, 1) => 1.0,
                        // between the columns of the corners: the row's own number
                        (_, 1) => *between.get_or_insert_with(|| coverage(px, py, *r, c)),
                        _ => coverage(px, py, *r, c),
                    };
                    if *inside { (1.0 - a) * covered } else { a * (1.0 - covered) }
                }
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `box_shadow_alphas` is `box_shadow_alpha` at every pixel, to the
    /// bit: a radius per corner, cuts inside and outside, small and large
    /// blurs, shapes that leave the picture.
    #[test]
    fn the_picture_of_a_box_shadow_is_the_formula_at_each_pixel() {
        let odd = Radii([[40.0, 20.0], [0.0, 0.0], [12.0, 30.0], [8.0, 8.0]]);
        type Cut = Option<(bool, [f32; 4], Radii)>;
        let cases: Vec<(u32, u32, [f32; 4], Radii, f32, Cut)> = vec![
            // no cut: a radius per corner (a plain radius is `shadow::alphas`)
            (300, 220, [30.0, 30.0, 270.0, 190.0], odd, 9.0, None),
            (640, 480, [70.5, 60.25, 569.5, 420.75], Radii::uniform(40.0), 12.0, None),
            // the shadow of a card one can see through: cut out under the card
            (420, 330, [40.0, 46.0, 380.0, 296.0], Radii::uniform(14.0), 12.0, Some((false, [40.0, 40.0, 380.0, 290.0], Radii::uniform(14.0)))),
            (421, 333, [40.3, 46.7, 380.3, 296.7], odd, 6.5, Some((false, [38.3, 40.7, 382.3, 290.7], odd))),
            // an inset shadow: inside the cut only
            (360, 260, [-20.0, 10.0, 340.0, 290.0], Radii::uniform(20.0), 10.0, Some((true, [0.0, 0.0, 360.0, 260.0], Radii::uniform(24.0)))),
            (200, 400, [8.5, 14.5, 190.5, 380.5], odd.clamped(182.0, 366.0), 20.0, Some((true, [0.5, 0.5, 199.5, 399.5], Radii([[30.0, 30.0], [0.0, 0.0], [50.0, 10.0], [0.0, 0.0]])))),
            // a small box with a wide blur, a cut with no size, a cut away from the picture, no blur
            (140, 120, [50.0, 40.0, 90.0, 80.0], Radii::uniform(6.0), 15.0, Some((false, [50.0, 40.0, 90.0, 80.0], Radii::ZERO))),
            (180, 150, [20.0, 20.0, 160.0, 130.0], Radii::uniform(10.0), 5.0, Some((false, [60.0, 60.0, 60.0, 100.0], Radii::ZERO))),
            (180, 150, [20.0, 20.0, 160.0, 130.0], Radii::uniform(10.0), 5.0, Some((true, [400.0, 20.0, 500.0, 130.0], Radii::uniform(4.0)))),
            (90, 70, [10.0, 10.0, 80.0, 60.0], odd.clamped(70.0, 50.0), 0.0, Some((false, [20.0, 20.0, 70.0, 50.0], Radii::uniform(5.0)))),
            (801, 603, [30.0, 30.0, 771.0, 573.0], Radii([[90.0, 60.0], [10.0, 80.0], [0.0, 0.0], [45.0, 45.0]]), 1.5, Some((false, [30.0, 28.0, 771.0, 571.0], Radii::uniform(33.0)))),
        ];
        let mut copies = 0;
        for (w, h, rect, radii, sigma, cut) in cases {
            let fast = box_shadow_alphas(w, h, rect, &radii, sigma, cut);
            let mut same_rows = 0;
            for y in 0..h {
                for x in 0..w {
                    let want = box_shadow_alpha(x as f32 + 0.5, y as f32 + 0.5, rect, &radii, sigma, cut);
                    let got = fast[(y * w + x) as usize];
                    assert_eq!(got.to_bits(), want.to_bits(), "{w}x{h} {rect:?} sigma {sigma} cut {cut:?}: pixel {x}, {y}: {got} against {want}");
                }
                same_rows += (y > 0 && fast[(y * w) as usize..((y + 1) * w) as usize] == fast[((y - 1) * w) as usize..(y * w) as usize]) as u32;
            }
            copies += (same_rows > h / 3) as u32;
        }
        assert!(copies >= 5, "the large boxes have rows that are the same: {copies}");
    }

    /// `cargo test --release -p rf-render --lib box_shadow_picture_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn box_shadow_picture_cost() {
        let card = |w: f32, h: f32, reach: f32| [reach, reach, reach + w, reach + h];
        for (name, w, h, rect, radii, sigma, cut) in [
            ("a card one can see through, 1100 x 900, blur 24", 1174u32, 986u32, card(1100.0, 900.0, 37.0), Radii::uniform(42.0), 12.0f32, Some((false, [37.0, 25.0, 1137.0, 925.0], Radii::uniform(42.0)))),
            ("a book cover, 240 x 340, blur 18, a radius per corner", 296, 396, card(240.0, 340.0, 28.0), Radii([[6.0, 6.0], [18.0, 18.0], [18.0, 18.0], [6.0, 6.0]]), 9.0, None),
            ("an inset shadow, 600 x 400, blur 30", 600, 400, [-10.0, 10.0, 610.0, 430.0], Radii::uniform(16.0), 15.0, Some((true, [0.0, 0.0, 600.0, 400.0], Radii::uniform(16.0)))),
            ("a small box with a wide blur, 80 x 80, blur 60", 262, 262, card(80.0, 80.0, 91.0), Radii([[8.0, 8.0], [0.0, 0.0], [8.0, 8.0], [0.0, 0.0]]), 30.0, None),
        ] {
            let time = |f: &dyn Fn() -> f32| {
                let mut best = f64::MAX;
                for _ in 0..7 {
                    let t0 = rf_util::time::Instant::now();
                    std::hint::black_box(f());
                    best = best.min(t0.elapsed().as_secs_f64() * 1e3);
                }
                best
            };
            let each = time(&|| (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| box_shadow_alpha(x as f32 + 0.5, y as f32 + 0.5, rect, &radii, sigma, cut)).sum());
            let fast = time(&|| box_shadow_alphas(w, h, rect, &radii, sigma, cut).iter().sum());
            println!("{name}: each pixel {each:.2} ms, now {fast:.2} ms ({:.1} times)", each / fast);
        }
    }

    #[test]
    fn radii_follow_the_css_rules() {
        // two radii that do not fit on a side shrink all by one factor
        let r = Radii([[60.0, 20.0], [60.0, 20.0], [0.0, 0.0], [10.0, 0.0]]).clamped(100.0, 50.0);
        let f = 100.0 / 120.0;
        assert_eq!(r.0[0], [60.0 * f, 20.0 * f]);
        assert_eq!(r.0[3], [0.0, 0.0], "one radius of 0 makes a square corner");
        assert_eq!(Radii::uniform(8.0).as_uniform(), Some(8.0));
        assert_eq!(r.as_uniform(), None);
        // the inner edge of a border: each radius loses the width of its side
        let inner = Radii::uniform(10.0).inset([2.0, 4.0, 12.0, 0.0]);
        assert_eq!(inner.0, [[10.0, 8.0], [6.0, 8.0], [0.0, 0.0], [0.0, 0.0]]);
        assert_eq!(Radii([[4.0, 4.0], [0.0, 0.0], [4.0, 2.0], [0.0, 0.0]]).grown(3.0).0, [[7.0, 7.0], [0.0, 0.0], [7.0, 5.0], [0.0, 0.0]]);
        assert_eq!(Radii::ZERO.mix(&Radii::uniform(10.0), 0.25), Radii::uniform(2.5));
    }

    #[test]
    fn gradients_blend_premultiplied_and_repeat() {
        let stops = [(0.0, 0xFFFF_0000), (0.5, 0x0000_00FF), (1.0, 0xFF00_00FF)];
        // red to transparent blue: half way it is half red, no blue (CSS)
        let c = gradient_at(&stops, false, 0.25);
        assert!((c[0] - 0.5).abs() < 1e-3 && c[2] == 0.0 && (c[3] - 0.5).abs() < 1e-3, "{c:?}");
        assert_eq!(gradient_at(&stops, false, -1.0), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(gradient_at(&stops, false, 2.0), [0.0, 0.0, 1.0, 1.0]);
        let two = [(0.25, 0xFF00_0000), (0.75, 0xFFFF_FFFF)];
        let a = gradient_at(&two, true, 0.5);
        let b = gradient_at(&two, true, 1.0);
        assert!((a[0] - 0.5).abs() < 1e-3 && (b[0] - 0.5).abs() < 1e-3, "{a:?} {b:?}");
        // positions never go down, and too many stops are thinned
        assert_eq!(usable_stops(&[(0.5, 1), (0.2, 2)]), [(0.5, 1), (0.5, 2)]);
        let many: Vec<(f32, u32)> = (0..50).map(|i| (i as f32 / 49.0, i)).collect();
        let thin = usable_stops(&many);
        assert!(thin.len() <= MAX_STOPS && thin[0].1 == 0 && thin.last().unwrap().1 == 49, "{thin:?}");
        // the CSS angle: 90 degrees runs left to right over the whole width
        let BoxFill::Linear { from, to, .. } = BoxFill::linear_css(&Rect::new(10.0, 20.0, 100.0, 40.0), 90.0, stops.to_vec().into(), false) else { panic!() };
        assert!((from.0 - 10.0).abs() < 1e-3 && (to.0 - 110.0).abs() < 1e-3 && (from.1 - 40.0).abs() < 1e-3, "{from:?} {to:?}");
    }

    #[test]
    fn borders_and_patterns() {
        let mut b = StyledBox::new(Rect::new(0.0, 0.0, 100.0, 10.0));
        b.border = [BorderSide::solid(8.0, 0xFF00_0000); 4];
        // top and bottom do not fit: both shrink
        assert_eq!(b.widths(), [5.0, 8.0, 5.0, 8.0]);
        assert_eq!(b.uniform_border(), None);
        b.rect.height = 100.0;
        assert_eq!(b.uniform_border(), Some((8.0, 0xFF00_0000)));
        b.border[1].style = BorderStyle::Dashed;
        assert_eq!(b.uniform_border(), None);
        b.border = [BorderSide::NONE; 4];
        assert_eq!((b.uniform_border(), b.is_visible()), (Some((0.0, 0)), false));
        // a side starts and ends with a whole dash, two thirds of the period
        let p = dash_period(100.0, 4.0);
        let n = (100.0 + p / 3.0) / p;
        assert!((n - n.round()).abs() < 1e-3 && (p - 12.0).abs() < 1.0, "{p}");
        let (count, first, step) = dot_places(100.0, 4.0);
        assert!((first + (count - 1.0) * step - 98.0).abs() < 1e-3 && (step - 8.0).abs() < 1.0);
        let o = StyledBox::outline(Rect::new(10.0, 10.0, 20.0, 20.0), Radii::uniform(4.0), 2.0, 3.0, BorderStyle::Solid, 0xFF00_00FF);
        assert_eq!((o.rect, o.radii), (Rect::new(5.0, 5.0, 30.0, 30.0), Radii::uniform(9.0)));
    }

    #[test]
    fn the_list_moves_measures_and_flattens_the_new_commands() {
        use crate::{Cmd, DisplayList};
        let stops: Stops = vec![(0.0, 0xFF00_0000), (1.0, 0xFFFF_FFFF)].into();
        let rect = Rect::new(10.0, 10.0, 40.0, 20.0);
        let mut inner = DisplayList::new();
        inner.styled_box(StyledBox { rect, radii: Radii([[4.0, 8.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]]), fill: BoxFill::linear_css(&rect, 90.0, stops, false), ..StyledBox::default() });
        inner.box_shadow(BoxShadow::inset(rect, Radii::uniform(3.0), 1.0, 1.0, 4.0, 0.0, 0xFF00_0000));
        inner.box_shadow(BoxShadow::outer(rect, Radii::ZERO, 0.0, 2.0, 6.0, 1.0, 0xFF00_0000));
        assert_eq!(inner.len(), 3);
        // what the three can touch: the outer shadow reaches 1 + 3 sigma + 1 past its spread
        let reach = 1.0 + crate::shadow::reach(3.0);
        assert_eq!(crate::bounds_of(&inner.cmds), Some([10.0 - reach, 12.0 - reach, 50.0 + reach, 32.0 + reach]));
        // a nested list is the same as its commands moved
        let mut outer = DisplayList::new();
        outer.list(Arc::new(inner.clone()), (5.0, 7.0));
        let flat = outer.flatten();
        assert_eq!((outer.total_len(), flat.len()), (3, 3));
        let Cmd::StyledBox(b) = &flat.cmds[0] else { panic!() };
        let BoxFill::Linear { from, to, .. } = &b.fill else { panic!() };
        assert_eq!((b.rect, *from, *to), (Rect::new(15.0, 17.0, 40.0, 20.0), (15.0, 27.0), (55.0, 27.0)));
        let Cmd::BoxShadow(s) = &flat.cmds[1] else { panic!() };
        assert_eq!((s.rect, s.cut), (Rect::new(16.0, 18.0, 40.0, 20.0), ShadowCut::Inside { rect: Rect::new(15.0, 17.0, 40.0, 20.0), radii: Radii::uniform(3.0) }));
        // nothing to see: no command
        let mut none = DisplayList::new();
        none.styled_box(StyledBox::new(rect));
        none.box_shadow(BoxShadow::outer(rect, Radii::ZERO, 0.0, 0.0, 4.0, 0.0, 0x00FF_FFFF));
        none.text_shadow(0, (0.0, 0.0), &[], crate::TextRender::default(), 1.0, 1.0, 2.0);
        assert!(none.is_empty());
        // a layer that could not get a texture: its opacity goes on every color
        let faded = crate::faded(&inner.cmds, 0.5);
        let Cmd::StyledBox(b) = &faded[0] else { panic!() };
        let BoxFill::Linear { stops, .. } = &b.fill else { panic!() };
        assert_eq!(stops[..], [(0.0, 0x8000_0000), (1.0, 0x80FF_FFFF)]);
    }

    #[test]
    fn tiles_share_their_edges_on_whole_pixels() {
        use crate::{Cmd, DisplayList, Image};
        let image = Arc::new(Image::new(2, 2, vec![0xFFFF_FFFF; 4]));
        let mut dl = DisplayList::new();
        dl.image_tiled(Rect::new(0.0, 0.0, 30.0, 10.0), Rect::new(-3.0, 2.0, 7.3, 5.0), image.clone(), 1.0, true, false, 1.5);
        let rects: Vec<Rect> = dl.cmds.iter().filter_map(|c| if let Cmd::Image { rect, .. } = c { Some(*rect) } else { None }).collect();
        // from before the area to past it, one row
        assert_eq!(rects.len(), 5);
        assert!(rects[0].x <= 0.0 && rects[4].x + rects[4].width >= 30.0);
        for pair in rects.windows(2) {
            // in device pixels (a renderer rounds an image's edges)
            let (end, start) = ((pair[0].x + pair[0].width) * 1.5, pair[1].x * 1.5);
            assert_eq!(end.round(), start.round(), "neighbours share the edge");
            assert!((start - start.round()).abs() < 1e-3 && (end - end.round()).abs() < 1e-3, "on a whole device pixel");
        }
        assert!(matches!(dl.cmds[0], Cmd::PushClip { .. }) && matches!(dl.cmds[6], Cmd::PopClip));
        // too many tiles: nothing
        let mut dl = DisplayList::new();
        dl.image_tiled(Rect::new(0.0, 0.0, 3000.0, 3000.0), Rect::new(0.0, 0.0, 2.0, 2.0), image, 1.0, true, true, 1.0);
        assert!(dl.is_empty());
    }

    #[test]
    fn shapes_and_shadows() {
        let rect = [10.0, 10.0, 110.0, 60.0];
        let radii = Radii([[30.0, 10.0], [0.0, 0.0], [20.0, 20.0], [0.0, 0.0]]);
        assert_eq!(coverage(60.5, 35.5, rect, &radii), 1.0);
        assert_eq!(coverage(10.5, 10.5, rect, &radii), 0.0, "cut by the top left ellipse");
        assert_eq!(coverage(109.5, 10.5, rect, &radii), 1.0, "a square corner");
        assert!((coverage(10.0, 35.0, rect, &radii) - 0.5).abs() < 1e-3);
        // on the ellipse: about half
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let (ex, ey) = (40.0 - 30.0 * k, 20.0 - 10.0 * k);
        assert!((coverage(ex, ey, rect, &radii) - 0.5).abs() < 0.1);
        // with one circular radius the blurred shape is the old formula
        for (x, y) in [(60.0, 35.0), (10.0, 35.0), (12.0, 12.0), (0.0, 0.0), (108.0, 58.0)] {
            let old = crate::shadow::alpha(x, y, rect, 6.0, 4.0);
            let new = shadow_alpha(x, y, rect, &Radii::uniform(6.0), 4.0);
            assert!((old - new).abs() < 1e-4, "{x} {y}: {old} {new}");
        }
        // an inset shadow is dark at the edge, clear in the middle, nothing outside
        let cut = Some((true, rect, Radii::ZERO));
        let hole = [10.0, 14.0, 110.0, 64.0];
        assert!(box_shadow_alpha(60.0, 10.5, hole, &Radii::ZERO, 3.0, cut) > 0.8);
        assert!(box_shadow_alpha(60.0, 40.0, hole, &Radii::ZERO, 3.0, cut) < 0.01);
        assert_eq!(box_shadow_alpha(60.0, 5.0, hole, &Radii::ZERO, 3.0, cut), 0.0);
        // an outer shadow is not drawn under its box
        let under = Some((false, rect, Radii::ZERO));
        assert_eq!(box_shadow_alpha(60.0, 35.0, rect, &Radii::ZERO, 3.0, under), 0.0);
        assert!(box_shadow_alpha(60.0, 8.0, rect, &Radii::ZERO, 3.0, under) > 0.1);
        let s = BoxShadow::inset(Rect::new(0.0, 0.0, 10.0, 10.0), Radii::uniform(3.0), 1.0, 2.0, 4.0, 1.0, 0xFF00_0000);
        assert_eq!((s.rect, s.radii, s.reach()), (Rect::new(2.0, 3.0, 8.0, 8.0), Radii::uniform(2.0), Rect::new(0.0, 0.0, 10.0, 10.0)));
    }
}
