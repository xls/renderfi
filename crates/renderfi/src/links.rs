//! Lines between laid-out things: the wires of a node graph, the
//! connectors of a diagram, the arrows of a flow chart.
//!
//! A widget reads where its anchors are (`WidgetCx::rect_of`), makes one
//! path for all lines of one look ([`link`] adds a line to a list of
//! path commands) and draws it with one command
//! (`Painter::stroke_path`). [`distance`] says how far a point is from a
//! path: the hit test of a line.

use rf_render::{PathVerb, Rect};

/// The side of a box a line leaves from: it goes straight out of that
/// side first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Side {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

impl Side {
    /// The direction out of the side.
    pub fn direction(self) -> (f32, f32) {
        match self {
            Side::Left => (-1.0, 0.0),
            Side::Right => (1.0, 0.0),
            Side::Top => (0.0, -1.0),
            Side::Bottom => (0.0, 1.0),
        }
    }

    /// The middle of this side of `r`.
    pub fn anchor(self, r: Rect) -> (f32, f32) {
        match self {
            Side::Left => (r.x, r.y + r.height / 2.0),
            Side::Right => (r.x + r.width, r.y + r.height / 2.0),
            Side::Top => (r.x + r.width / 2.0, r.y),
            Side::Bottom => (r.x + r.width / 2.0, r.y + r.height),
        }
    }

    pub fn parse(word: &str) -> Option<Side> {
        Some(match word {
            "left" => Side::Left,
            "right" => Side::Right,
            "top" => Side::Top,
            "bottom" => Side::Bottom,
            _ => return None,
        })
    }
}

/// How a line goes from one anchor to the other.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LinkShape {
    /// A soft S curve.
    #[default]
    Bezier,
    /// Straight pieces with right angles.
    Step,
    /// Like `Step`, with corners rounded by this radius.
    Smooth(f32),
    /// One straight line.
    Straight,
}

/// One end of a line: a point and the side it leaves from.
pub type End = ((f32, f32), Side);

/// How far a line goes straight out of its side before it turns.
const STUB: f32 = 16.0;

/// The corner points of a step line (both ends included).
fn corners(from: End, to: End) -> ([(f32, f32); 6], usize) {
    let ((x0, y0), s0) = from;
    let ((x1, y1), s1) = to;
    let (d0, d1) = (s0.direction(), s1.direction());
    // a short piece straight out of each side
    let a = (x0 + d0.0 * STUB, y0 + d0.1 * STUB);
    let b = (x1 + d1.0 * STUB, y1 + d1.1 * STUB);
    let (h0, h1) = (d0.0 != 0.0, d1.0 != 0.0);
    let mut out = [(0.0, 0.0); 6];
    let mut n = 0;
    let mut push = |p: (f32, f32)| {
        out[n] = p;
        n += 1;
    };
    push((x0, y0));
    push(a);
    match (h0, h1) {
        // both leave sideways: one piece up or down between them
        (true, true) => {
            let mid = if (b.0 - a.0) * d0.0 >= 0.0 && d0.0 != d1.0 {
                (a.0 + b.0) / 2.0
            } else if d0.0 > 0.0 {
                a.0.max(b.0)
            } else {
                a.0.min(b.0)
            };
            push((mid, a.1));
            push((mid, b.1));
        }
        (false, false) => {
            let mid = if (b.1 - a.1) * d0.1 >= 0.0 && d0.1 != d1.1 {
                (a.1 + b.1) / 2.0
            } else if d0.1 > 0.0 {
                a.1.max(b.1)
            } else {
                a.1.min(b.1)
            };
            push((a.0, mid));
            push((b.0, mid));
        }
        (true, false) => push((b.0, a.1)),
        (false, true) => push((a.0, b.1)),
    }
    push(b);
    push((x1, y1));
    (out, n)
}

/// Add a line from `from` to `to` to `out` (a `MoveTo` and what follows).
pub fn link(out: &mut Vec<PathVerb>, from: End, to: End, shape: LinkShape) {
    let ((x0, y0), s0) = from;
    let ((x1, y1), s1) = to;
    out.push(PathVerb::MoveTo(x0, y0));
    match shape {
        LinkShape::Straight => out.push(PathVerb::LineTo(x1, y1)),
        LinkShape::Bezier => {
            let (d0, d1) = (s0.direction(), s1.direction());
            // the handles reach out of the sides: further when the ends are far apart
            let reach = |d: (f32, f32)| {
                let along = (x1 - x0) * d.0 + (y1 - y0) * d.1;
                (along.abs() * 0.5).max(if along < 0.0 { 60.0 } else { 24.0 })
            };
            let (r0, r1) = (reach(d0), reach((-d1.0, -d1.1)));
            out.push(PathVerb::CubicTo(x0 + d0.0 * r0, y0 + d0.1 * r0, x1 + d1.0 * r1, y1 + d1.1 * r1, x1, y1));
        }
        LinkShape::Step | LinkShape::Smooth(_) => {
            let (pts, n) = corners(from, to);
            let radius = if let LinkShape::Smooth(r) = shape { r.max(0.0) } else { 0.0 };
            for i in 1..n {
                let p = pts[i];
                if radius <= 0.0 || i == n - 1 {
                    out.push(PathVerb::LineTo(p.0, p.1));
                    continue;
                }
                // a rounded corner at p, between the pieces before and after
                let (a, b) = (pts[i - 1], pts[i + 1]);
                let (la, lb) = (((p.0 - a.0).abs() + (p.1 - a.1).abs()) / 2.0, ((b.0 - p.0).abs() + (b.1 - p.1).abs()) / 2.0);
                let r = radius.min(la).min(lb);
                if r <= 0.01 {
                    out.push(PathVerb::LineTo(p.0, p.1));
                    continue;
                }
                let unit = |from: (f32, f32), to: (f32, f32)| {
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                    (dx / len, dy / len)
                };
                let (ua, ub) = (unit(a, p), unit(p, b));
                out.push(PathVerb::LineTo(p.0 - ua.0 * r, p.1 - ua.1 * r));
                out.push(PathVerb::QuadTo(p.0, p.1, p.0 + ub.0 * r, p.1 + ub.1 * r));
            }
        }
    }
}

/// The middle of the line [`link`] makes, where a label goes.
pub fn middle(from: End, to: End, shape: LinkShape) -> (f32, f32) {
    let mut verbs = Vec::with_capacity(12);
    link(&mut verbs, from, to, shape);
    point_at(&verbs, 0.5)
}

/// The straight pieces of a path (curves in short pieces).
fn flatten(verbs: &[PathVerb], mut line: impl FnMut((f32, f32), (f32, f32))) {
    const STEPS: usize = 12;
    let (mut cur, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) => {
                cur = (x, y);
                start = cur;
            }
            PathVerb::LineTo(x, y) => {
                line(cur, (x, y));
                cur = (x, y);
            }
            PathVerb::QuadTo(cx, cy, x, y) => {
                let p0 = cur;
                for i in 1..=STEPS {
                    let t = i as f32 / STEPS as f32;
                    let u = 1.0 - t;
                    let p = (u * u * p0.0 + 2.0 * u * t * cx + t * t * x, u * u * p0.1 + 2.0 * u * t * cy + t * t * y);
                    line(cur, p);
                    cur = p;
                }
            }
            PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                let p0 = cur;
                for i in 1..=STEPS {
                    let t = i as f32 / STEPS as f32;
                    let u = 1.0 - t;
                    let (c0, c1, c2, c3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    let p = (c0 * p0.0 + c1 * ax + c2 * bx + c3 * x, c0 * p0.1 + c1 * ay + c2 * by + c3 * y);
                    line(cur, p);
                    cur = p;
                }
            }
            PathVerb::Close => {
                line(cur, start);
                cur = start;
            }
        }
    }
}

/// How far the point (x, y) is from the lines of a path: the hit test of
/// a wire is `distance(path, x, y) <= width / 2 + some room`. Curves are
/// measured in short straight pieces. `f32::INFINITY` for an empty path.
pub fn distance(verbs: &[PathVerb], x: f32, y: f32) -> f32 {
    let mut best = f32::INFINITY;
    flatten(verbs, |a, b| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, py) = (a.0 + dx * t - x, a.1 + dy * t - y);
        best = best.min(px * px + py * py);
    });
    best.sqrt()
}

/// The point at `part` (0 to 1) of the length of a path, and the
/// direction the path has there (a unit vector): for a label or an arrow
/// head.
pub fn point_and_direction(verbs: &[PathVerb], part: f32) -> ((f32, f32), (f32, f32)) {
    let mut total = 0.0;
    flatten(verbs, |a, b| total += ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt());
    let want = total * part.clamp(0.0, 1.0);
    let (mut gone, mut found) = (0.0, None);
    let mut last = ((0.0, 0.0), (1.0, 0.0));
    flatten(verbs, |a, b| {
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if len <= 0.0 {
            return;
        }
        let dir = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        if found.is_none() && gone + len >= want {
            let t = (want - gone) / len;
            found = Some(((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), dir));
        }
        gone += len;
        last = (b, dir);
    });
    found.unwrap_or(match verbs.first() {
        Some(PathVerb::MoveTo(x, y)) if total == 0.0 => ((*x, *y), (1.0, 0.0)),
        _ => last,
    })
}

/// The point at `part` (0 to 1) of the length of a path.
pub fn point_at(verbs: &[PathVerb], part: f32) -> (f32, f32) {
    point_and_direction(verbs, part).0
}

/// The box around the points of a path (control points too, so it may be
/// a little larger than the line). `None` for an empty path.
pub fn bounds(verbs: &[PathVerb]) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut add = |x: f32, y: f32| {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    };
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => add(x, y),
            PathVerb::QuadTo(a, b, x, y) => {
                add(a, b);
                add(x, y);
            }
            PathVerb::CubicTo(a, b, c, d, x, y) => {
                add(a, b);
                add(c, d);
                add(x, y);
            }
            PathVerb::Close => {}
        }
    }
    (x0 <= x1).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: End = ((0.0, 0.0), Side::Right);
    const B: End = ((100.0, 60.0), Side::Left);

    #[test]
    fn every_shape_starts_and_ends_at_the_anchors() {
        for shape in [LinkShape::Bezier, LinkShape::Step, LinkShape::Smooth(8.0), LinkShape::Straight] {
            let mut v = Vec::new();
            link(&mut v, A, B, shape);
            assert_eq!(v[0], PathVerb::MoveTo(0.0, 0.0), "{shape:?}");
            let end = point_at(&v, 1.0);
            assert!((end.0 - 100.0).abs() < 1e-3 && (end.1 - 60.0).abs() < 1e-3, "{shape:?}");
            assert!(distance(&v, 0.0, 0.0) < 1e-3 && distance(&v, 100.0, 60.0) < 1e-3, "{shape:?}");
        }
    }

    #[test]
    fn a_step_line_has_right_angles() {
        let mut v = Vec::new();
        link(&mut v, A, B, LinkShape::Step);
        let pts: Vec<(f32, f32)> = v
            .iter()
            .map(|v| match *v {
                PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => (x, y),
                _ => panic!("only lines"),
            })
            .collect();
        assert_eq!(pts, vec![(0.0, 0.0), (16.0, 0.0), (50.0, 0.0), (50.0, 60.0), (84.0, 60.0), (100.0, 60.0)]);
        // the middle of the line is on its upright piece, and goes down there
        assert_eq!(point_and_direction(&v, 0.5), ((50.0, 30.0), (0.0, 1.0)));
        assert_eq!(middle(A, B, LinkShape::Step), (50.0, 30.0));
    }

    #[test]
    fn distance_is_the_hit_test_of_a_line() {
        let mut v = Vec::new();
        link(&mut v, A, B, LinkShape::Straight);
        assert!(distance(&v, 50.0, 30.0) < 1e-3);
        assert_eq!(distance(&v, -10.0, 0.0), 10.0, "past the end: the distance to the end point");
        assert_eq!(distance(&[], 0.0, 0.0), f32::INFINITY);
        // two lines in one path: the nearest one counts
        link(&mut v, ((0.0, 200.0), Side::Right), ((100.0, 200.0), Side::Left), LinkShape::Straight);
        assert_eq!(distance(&v, 50.0, 190.0), 10.0);
        assert_eq!(bounds(&v), Some(Rect::new(0.0, 0.0, 100.0, 200.0)));
    }

    #[test]
    fn a_curve_to_the_back_still_leaves_from_its_side() {
        // the target is to the left of the source: the curve first goes right
        let mut v = Vec::new();
        link(&mut v, ((100.0, 0.0), Side::Right), ((0.0, 0.0), Side::Left), LinkShape::Bezier);
        let PathVerb::CubicTo(ax, _, bx, _, _, _) = v[1] else { panic!("a curve") };
        assert!(ax > 100.0 && bx < 0.0);
    }
}
