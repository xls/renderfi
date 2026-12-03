//! The paint order of planes that share one 3D space (CSS
//! `transform-style: preserve-3d`).
//!
//! A renderer draws a display list in order and has no depth buffer. So
//! the planes of a 3D space are painted from back to front. While no two
//! planes cross, the order is the depth of the middle of each plane: one
//! sort, as cheap as it can be. Two planes that cross have no such order:
//! each is in front of the other on one side of the line where they meet.
//! Then the planes are cut into parts with a BSP tree (binary space
//! partitioning), the way browsers do it:
//!
//! - One plane is the root. Every other plane is behind it, in front of
//!   it, in the same plane, or on both sides. A plane on both sides is cut
//!   in two along the line where it meets the root's plane.
//! - The same is done with the planes behind and with the planes in
//!   front. The paint order is: all that is behind, the root, all that is
//!   in front.
//!
//! A part is the whole plane with a [`Cut`]: lines on the screen, and the
//! part is what is on the kept side of each. The two parts of a plane have
//! the same line with opposite signs, and the edge is hard, so they meet
//! with no gap. The plane that cut them is drawn whole between them.
//!
//! # Cost and limits
//!
//! - The test "do two planes cross" looks at every pair, with their boxes
//!   on screen first. Spaces with more than [`MAX_PLANES`] planes are
//!   never cut (sorted by the middle only).
//! - A part has at most `max_cut` lines (never more than [`MAX_CUT`]) and
//!   a space at most [`MAX_PARTS`] parts. A plane that would need more
//!   stays whole on the side where its middle is.
//! - Keep the result while the planes do not change: [`paint_order`] is
//!   pure, and the same input gives the same output.
//! - What is behind the eye is not looked at: a plane is cut where it is
//!   in front of the eye.

use crate::effect::{self, Cut, MAX_CUT, Matrix3d, NO_CUT};

/// Spaces with more planes are sorted by the middle of each plane only.
pub const MAX_PLANES: usize = 128;

/// The most parts the planes of one space are cut into.
pub const MAX_PARTS: usize = 256;

/// Planes nearer than this to another plane (pixels) count as touching it,
/// not as crossing it: the sides of a cube meet at their edges.
const NEAR: f64 = 0.05;

/// Nothing nearer to the eye than this `w` is looked at.
const MIN_W: f64 = 1e-3;

/// With up to this many planes in a list, the root is the plane that cuts
/// the fewest others. In a longer list it is the first one.
const PICK_ROOT: usize = 32;

/// One plane of a 3D space: the box `rect` (x, y, width, height) of the
/// plane z = 0, put into the space by `matrix`. The space is seen along its z
/// axis, after the division by w: more z is nearer to the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub matrix: Matrix3d,
    pub rect: [f32; 4],
}

/// A plane, or a part of one, in paint order.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The index of the plane in the list given to [`paint_order`].
    pub plane: u32,
    /// The lines that cut the part out of the plane, in the coordinates of
    /// the space on screen (x / w, y / w). `None`: the whole plane.
    pub cut: Option<Box<Cut>>,
}

/// What [`paint_order`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    /// Back to front. Every plane is here once, or in parts.
    pub parts: Vec<Part>,
    /// Two planes cross: the order is the BSP tree's.
    pub crossing: bool,
}

/// The depth of the middle of the plane: more is nearer to the eye.
/// `f32::MAX` when the middle is behind the eye.
pub fn depth(q: &Quad) -> f32 {
    depth_at(&q.matrix, q.rect[0] + q.rect[2] / 2.0, q.rect[1] + q.rect[3] / 2.0)
}

/// The depth of the point (x, y) of the plane z = 0 under `m`.
pub fn depth_at(m: &Matrix3d, x: f32, y: f32) -> f32 {
    let z = m[2] * x + m[6] * y + m[14];
    let w = m[3] * x + m[7] * y + m[15];
    if w > 1e-6 { z / w } else { f32::MAX }
}

/// Where the eye sees the plane z = 0 under `m` at the point (x, y) of the
/// screen: how near that point of the plane is (more is nearer), and the
/// point in the plane's own coordinates. `None`: the plane is not there
/// (it is seen from the side, or that part is behind the eye).
pub fn depth_under(m: &Matrix3d, x: f32, y: f32) -> Option<(f32, (f32, f32))> {
    let back = effect::invert_homography(&effect::homography(m))?;
    let (lx, ly) = effect::map_point3d(&back, x, y)?;
    let depth = depth_at(m, lx, ly);
    (depth != f32::MAX).then_some((depth, (lx, ly)))
}

/// The planes from back to front. Planes that cross are cut into parts
/// with at most `max_cut` lines each.
pub fn paint_order(quads: &[Quad], max_cut: usize) -> Order {
    // by the depth of the middle (stable: equal depths keep their order)
    let mut sorted: Vec<(f32, u32)> = quads.iter().enumerate().map(|(i, q)| (depth(q), i as u32)).collect();
    rf_util::sort::sort_by(&mut sorted, |a, b| a.0.total_cmp(&b.0));
    let whole = |sorted: &[(f32, u32)]| sorted.iter().map(|&(_, plane)| Part { plane, cut: None }).collect();
    if quads.len() < 2 || quads.len() > MAX_PLANES {
        return Order { parts: whole(&sorted), crossing: false };
    }
    let shapes: Vec<Option<Shape>> = quads.iter().map(Shape::new).collect();
    let crossing = (0..shapes.len()).any(|i| (i + 1..shapes.len()).any(|j| matches!((&shapes[i], &shapes[j]), (Some(a), Some(b)) if crosses(a, b))));
    if !crossing {
        return Order { parts: whole(&sorted), crossing: false };
    }
    let mut tree = Tree { faces: shapes.iter().map(|s| s.as_ref().map(|s| s.face)).collect(), max_cut: max_cut.min(MAX_CUT), count: quads.len(), out: Vec::with_capacity(quads.len() + 8) };
    // a plane with nothing to see (behind the eye, or seen from the side) comes first
    let (mut list, mut parts) = (Vec::new(), Vec::new());
    for &(_, plane) in &sorted {
        match &shapes[plane as usize] {
            Some(s) => list.push(Piece { plane, points: s.points.clone(), lines: Vec::new() }),
            None => parts.push(Part { plane, cut: None }),
        }
    }
    tree.build(list);
    parts.extend(tree.out.into_iter().map(|p| {
        let cut = (!p.lines.is_empty()).then(|| {
            let mut cut = Box::new([NO_CUT; MAX_CUT]);
            for (to, l) in cut.iter_mut().zip(&p.lines) {
                *to = [l[0] as f32, l[1] as f32, l[2] as f32];
            }
            cut
        });
        Part { plane: p.plane, cut }
    }));
    Order { parts, crossing: true }
}

type Point = [f64; 3];

/// A plane of the space: `n . p + d = 0`. `n` is one long and points to
/// the eye (`n[2] > 0`).
#[derive(Clone, Copy)]
struct Face {
    n: Point,
    d: f64,
}

impl Face {
    /// How far `p` is in front of the plane (negative: behind it).
    fn side(&self, p: &Point) -> f64 {
        self.n[0] * p[0] + self.n[1] * p[1] + self.n[2] * p[2] + self.d
    }
}

/// A plane's box in the space, where it is in front of the eye.
struct Shape {
    points: Vec<Point>,
    face: Face,
    /// The box around it on screen: x0, y0, x1, y1.
    bounds: [f64; 4],
}

impl Shape {
    /// `None`: there is nothing to see of the plane (an empty box, all of
    /// it behind the eye, or seen from the side).
    fn new(q: &Quad) -> Option<Shape> {
        let m = &q.matrix;
        if !(q.rect[2] > 0.0 && q.rect[3] > 0.0) || !m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let r = [q.rect[0], q.rect[1], q.rect[0] + q.rect[2], q.rect[1] + q.rect[3]];
        // the corners with their w
        let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| {
            let (x, y) = (x as f64, y as f64);
            [0, 1, 2, 3].map(|row| m[row] as f64 * x + m[4 + row] as f64 * y + m[12 + row] as f64)
        });
        // cut away what is behind the eye, then divide by w
        let mut points: Vec<Point> = Vec::with_capacity(5);
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            if a[3] >= MIN_W {
                points.push([a[0] / a[3], a[1] / a[3], a[2] / a[3]]);
            }
            if (a[3] >= MIN_W) != (b[3] >= MIN_W) {
                let t = (MIN_W - a[3]) / (b[3] - a[3]);
                let p = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
                points.push([p[0] / MIN_W, p[1] / MIN_W, p[2] / MIN_W]);
            }
        }
        if points.len() < 3 {
            return None;
        }
        // the normal: the sum of the cross products of the edges (Newell)
        let mut n = [0.0; 3];
        let mut middle = [0.0; 3];
        for (i, a) in points.iter().enumerate() {
            let b = &points[(i + 1) % points.len()];
            n[0] += (a[1] - b[1]) * (a[2] + b[2]);
            n[1] += (a[2] - b[2]) * (a[0] + b[0]);
            n[2] += (a[0] - b[0]) * (a[1] + b[1]);
            middle = [middle[0] + a[0], middle[1] + a[1], middle[2] + a[2]];
        }
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !(len.is_finite() && len > 1e-9) {
            return None;
        }
        let k = if n[2] < 0.0 { -1.0 / len } else { 1.0 / len };
        let n = [n[0] * k, n[1] * k, n[2] * k];
        // seen from the side: it shows nothing and cuts no line on screen
        if n[2] < 1e-7 {
            return None;
        }
        let count = points.len() as f64;
        let d = -(n[0] * middle[0] + n[1] * middle[1] + n[2] * middle[2]) / count;
        let mut bounds = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &points {
            bounds = [bounds[0].min(p[0]), bounds[1].min(p[1]), bounds[2].max(p[0]), bounds[3].max(p[1])];
        }
        Some(Shape { points, face: Face { n, d }, bounds })
    }
}

/// The nearest and the furthest side of `points` seen from `face`.
fn sides(points: &[Point], face: &Face) -> (f64, f64) {
    points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
        let s = face.side(p);
        (lo.min(s), hi.max(s))
    })
}

/// True when `points` has a part on each side of `face`.
fn straddles(points: &[Point], face: &Face) -> bool {
    let (lo, hi) = sides(points, face);
    lo < -NEAR && hi > NEAR
}

/// The two points where the outline of `points` goes through `face`.
fn meets(points: &[Point], face: &Face) -> Option<(Point, Point)> {
    let mut found: [Option<Point>; 2] = [None, None];
    for (i, a) in points.iter().enumerate() {
        let b = &points[(i + 1) % points.len()];
        let (sa, sb) = (face.side(a), face.side(b));
        if (sa < 0.0) != (sb < 0.0) {
            let t = sa / (sa - sb);
            let p = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
            match found {
                [None, _] => found[0] = Some(p),
                _ => found[1] = Some(p),
            }
        }
    }
    Some((found[0]?, found[1]?))
}

/// True when the two boxes go through each other: each has a part on both
/// sides of the other's plane, and the two lines they cut out of each
/// other overlap.
fn crosses(a: &Shape, b: &Shape) -> bool {
    if a.bounds[0] > b.bounds[2] || b.bounds[0] > a.bounds[2] || a.bounds[1] > b.bounds[3] || b.bounds[1] > a.bounds[3] {
        return false;
    }
    if !straddles(&a.points, &b.face) || !straddles(&b.points, &a.face) {
        return false;
    }
    let (Some((a0, a1)), Some((b0, b1))) = (meets(&a.points, &b.face), meets(&b.points, &a.face)) else { return false };
    // all four points are on the line where the planes meet: compare along it
    let along = [a1[0] - a0[0], a1[1] - a0[1], a1[2] - a0[2]];
    let len2 = along[0] * along[0] + along[1] * along[1] + along[2] * along[2];
    if len2 < NEAR * NEAR {
        return false;
    }
    let at = |p: &Point| ((p[0] - a0[0]) * along[0] + (p[1] - a0[1]) * along[1] + (p[2] - a0[2]) * along[2]) / len2;
    let (t0, t1) = (at(&b0), at(&b1));
    let shared = t0.max(t1).min(1.0) - t0.min(t1).max(0.0);
    shared * len2.sqrt() > NEAR
}

/// A plane or a part of one while the tree is built.
struct Piece {
    plane: u32,
    points: Vec<Point>,
    /// The lines that cut it out of its plane, on screen.
    lines: Vec<Point>,
}

struct Tree {
    /// The plane of each input plane.
    faces: Vec<Option<Face>>,
    max_cut: usize,
    /// How many pieces there are so far.
    count: usize,
    /// The pieces in paint order.
    out: Vec<Piece>,
}

impl Tree {
    /// Add the pieces of `list` to `out`, from back to front.
    fn build(&mut self, mut list: Vec<Piece>) {
        if list.len() < 2 {
            self.out.extend(list);
            return;
        }
        // the root: the piece whose plane cuts the fewest others
        let mut root = 0;
        if list.len() <= PICK_ROOT {
            let mut best = usize::MAX;
            for (i, p) in list.iter().enumerate() {
                let face = self.face(p);
                let cuts = list.iter().filter(|q| straddles(&q.points, &face)).count();
                if cuts < best {
                    (best, root) = (cuts, i);
                }
                if cuts == 0 {
                    break;
                }
            }
        }
        let face = self.face(&list[root]);
        // behind the root, in its plane before it and after it, in front of it
        let (mut back, mut before, mut after, mut front) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut root_piece = None;
        for (i, piece) in list.drain(..).enumerate() {
            if i == root {
                root_piece = Some(piece);
                continue;
            }
            let (lo, hi) = sides(&piece.points, &face);
            if lo >= -NEAR && hi <= NEAR {
                // the same plane: the order they came in
                if i < root { before.push(piece) } else { after.push(piece) }
            } else if lo >= -NEAR {
                front.push(piece);
            } else if hi <= NEAR {
                back.push(piece);
            } else {
                match self.split(&piece, &face) {
                    Some((b, f)) => {
                        back.push(b);
                        front.push(f);
                    }
                    // not cut: where its middle is
                    None => {
                        let middle = piece.points.iter().map(|p| face.side(p)).sum::<f64>();
                        if middle < 0.0 { back.push(piece) } else { front.push(piece) }
                    }
                }
            }
        }
        self.build(back);
        self.out.extend(before);
        self.out.extend(root_piece);
        self.out.extend(after);
        self.build(front);
    }

    fn face(&self, p: &Piece) -> Face {
        self.faces[p.plane as usize].expect("a piece has a plane")
    }

    /// `piece` cut by `face`: the part behind it and the part in front.
    /// `None`: it is not cut (a limit is reached, or there is no line).
    fn split(&mut self, piece: &Piece, face: &Face) -> Option<(Piece, Piece)> {
        if piece.lines.len() >= self.max_cut || self.count >= MAX_PARTS {
            return None;
        }
        let (mut back, mut front) = (Vec::with_capacity(6), Vec::with_capacity(6));
        for (i, a) in piece.points.iter().enumerate() {
            let b = &piece.points[(i + 1) % piece.points.len()];
            let (sa, sb) = (face.side(a), face.side(b));
            if sa >= 0.0 {
                front.push(*a);
            }
            if sa <= 0.0 {
                back.push(*a);
            }
            if (sa < 0.0 && sb > 0.0) || (sa > 0.0 && sb < 0.0) {
                let t = sa / (sa - sb);
                let p = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
                front.push(p);
                back.push(p);
            }
        }
        if back.len() < 3 || front.len() < 3 {
            return None;
        }
        // The line on screen where the two planes meet: both plane
        // equations hold there, and z drops out of this sum of them.
        let own = self.face(piece);
        let line = [own.n[2] * face.n[0] - face.n[2] * own.n[0], own.n[2] * face.n[1] - face.n[2] * own.n[1], own.n[2] * face.d - face.n[2] * own.d];
        let len = line[0].hypot(line[1]);
        if !(len.is_finite() && len > 1e-12) {
            return None;
        }
        let mut line = line.map(|v| v / len);
        // the front part is on the kept side
        let count = front.len() as f64;
        let middle = front.iter().fold((0.0, 0.0), |m, p| (m.0 + p[0] / count, m.1 + p[1] / count));
        if line[0] * middle.0 + line[1] * middle.1 + line[2] < 0.0 {
            line = line.map(|v| -v);
        }
        self.count += 1;
        let part = |points: Vec<Point>, line: Point| {
            let mut lines = piece.lines.clone();
            lines.push(line);
            Piece { plane: piece.plane, points, lines }
        };
        Some((part(back, line.map(|v| -v)), part(front, line)))
    }
}
