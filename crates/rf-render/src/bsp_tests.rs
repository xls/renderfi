//! Tests for the paint order of planes in one 3D space (`bsp.rs`). They
//! draw nothing: the pictures are tested with the renderers
//! (`tests/gpu/space3d.rs`).

use crate::bsp::{MAX_PARTS, Order, Quad, depth_under, paint_order};
use crate::effect::{IDENTITY3D, MAX_CUT, Matrix3d, NO_CUT, mul3d, perspective3d, rotate3d, translate3d};

/// A 100 x 100 box around (0, 0), put into space by `m`.
fn quad(m: Matrix3d) -> Quad {
    Quad { matrix: m, rect: [-50.0, -50.0, 100.0, 100.0] }
}

fn turn_y(degrees: f32) -> Matrix3d {
    rotate3d(0.0, 1.0, 0.0, degrees)
}

/// The planes of the parts, in paint order.
fn planes(order: &Order) -> Vec<u32> {
    order.parts.iter().map(|p| p.plane).collect()
}

/// True when the point (x, y) of the screen is on the kept side of every
/// line of part `i`.
fn keeps(order: &Order, i: usize, x: f32, y: f32) -> bool {
    order.parts[i].cut.as_ref().is_none_or(|cut| cut.iter().all(|l| l[0] * x + l[1] * y + l[2] >= 0.0))
}

/// The plane that is painted last at the point (x, y) of the screen, of
/// the planes that are there.
fn on_top(quads: &[Quad], order: &Order, x: f32, y: f32) -> Option<u32> {
    let inside = |q: &Quad| depth_under(&q.matrix, x, y).is_some_and(|(_, (lx, ly))| lx > q.rect[0] && ly > q.rect[1] && lx < q.rect[0] + q.rect[2] && ly < q.rect[1] + q.rect[3]);
    (0..order.parts.len()).rev().find(|&i| inside(&quads[order.parts[i].plane as usize]) && keeps(order, i, x, y)).map(|i| order.parts[i].plane)
}

/// The plane that is nearest to the eye at the point (x, y) of the screen.
fn nearest(quads: &[Quad], x: f32, y: f32) -> Option<u32> {
    let mut best: Option<(f32, u32)> = None;
    for (i, q) in quads.iter().enumerate() {
        if let Some((depth, (lx, ly))) = depth_under(&q.matrix, x, y)
            && lx > q.rect[0]
            && ly > q.rect[1]
            && lx < q.rect[0] + q.rect[2]
            && ly < q.rect[1] + q.rect[3]
            && best.is_none_or(|b| depth > b.0)
        {
            best = Some((depth, i as u32));
        }
    }
    best.map(|b| b.1)
}

/// At every point of a grid: the plane painted last is the nearest one.
/// Points next to an edge or to a line where planes meet are left out
/// (the answer changes within two pixels around them).
fn check_everywhere(quads: &[Quad], order: &Order) -> usize {
    let mut checked = 0;
    for y in (-150..150).step_by(3) {
        for x in (-150..150).step_by(3) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let want = nearest(quads, x, y);
            if [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0), (-2.0, -2.0), (2.0, 2.0), (-2.0, 2.0), (2.0, -2.0)].iter().any(|d| nearest(quads, x + d.0, y + d.1) != want) {
                continue;
            }
            assert_eq!(on_top(quads, order, x, y), want, "at {x} {y}: {:?}", order.parts);
            checked += want.is_some() as usize;
        }
    }
    checked
}

#[test]
fn planes_that_do_not_cross_are_sorted_by_the_middle() {
    // three planes one behind the other, given from front to back
    let quads = [quad(translate3d(0.0, 0.0, 40.0)), quad(IDENTITY3D), quad(translate3d(0.0, 0.0, -40.0))];
    let order = paint_order(&quads, MAX_CUT);
    assert!(!order.crossing && order.parts.iter().all(|p| p.cut.is_none()));
    assert_eq!(planes(&order), [2, 1, 0]);
    // the same depth: the order they came in
    let quads = [quad(translate3d(30.0, 0.0, 0.0)), quad(IDENTITY3D), quad(translate3d(-30.0, 0.0, 0.0))];
    assert_eq!(planes(&paint_order(&quads, MAX_CUT)), [0, 1, 2]);
    // one plane, no plane
    assert_eq!(planes(&paint_order(&quads[..1], MAX_CUT)), [0]);
    assert!(paint_order(&[], MAX_CUT).parts.is_empty());
}

#[test]
fn the_sides_of_a_cube_touch_and_are_not_cut() {
    // six sides around the middle, the cube turned and seen with perspective
    let side = |m: Matrix3d| mul3d(&m, &translate3d(0.0, 0.0, 50.0));
    let sides = [side(IDENTITY3D), side(turn_y(90.0)), side(turn_y(180.0)), side(turn_y(-90.0)), side(rotate3d(1.0, 0.0, 0.0, 90.0)), side(rotate3d(1.0, 0.0, 0.0, -90.0))];
    for degrees in [0.0, 17.0, 45.0, 90.0, 133.0, 250.0] {
        let cube = mul3d(&perspective3d(400.0), &mul3d(&rotate3d(1.0, 0.0, 0.0, -20.0), &turn_y(degrees)));
        let quads: Vec<Quad> = sides.iter().map(|s| quad(mul3d(&cube, s))).collect();
        let order = paint_order(&quads, MAX_CUT);
        assert!(!order.crossing, "turned by {degrees}");
        assert_eq!(order.parts.len(), 6);
        assert!(order.parts.iter().all(|p| p.cut.is_none()));
        // the order is the one of the middles
        let mut by_depth: Vec<u32> = (0..6).collect();
        by_depth.sort_by(|a, b| crate::bsp::depth(&quads[*a as usize]).total_cmp(&crate::bsp::depth(&quads[*b as usize])));
        assert_eq!(planes(&order), by_depth, "turned by {degrees}");
    }
}

#[test]
fn two_planes_that_cross_are_painted_in_three_parts() {
    for (a, b) in [(30.0, -30.0), (10.0, -60.0), (70.0, -70.0), (45.0, 0.0), (-20.0, 50.0)] {
        for eye in [0.0, 400.0] {
            let seen = if eye > 0.0 { perspective3d(eye) } else { IDENTITY3D };
            let quads = [quad(mul3d(&seen, &turn_y(a))), quad(mul3d(&seen, &turn_y(b)))];
            let order = paint_order(&quads, MAX_CUT);
            assert!(order.crossing, "{a} {b}");
            // one plane whole, between the two parts of the other one
            let p = planes(&order);
            assert!(p == [0, 1, 0] || p == [1, 0, 1], "{a} {b}: {p:?}");
            assert!(order.parts[1].cut.is_none());
            let (back, front) = (order.parts[0].cut.as_ref().unwrap(), order.parts[2].cut.as_ref().unwrap());
            // the same line with opposite signs, and no other line
            assert_eq!(back[0], front[0].map(|v| -v), "{a} {b}");
            assert!(back[1..].iter().chain(&front[1..]).all(|l| *l == NO_CUT));
            // both turn around the y axis through the middle: they meet at x = 0
            assert!(front[0][1].abs() < 1e-4 && front[0][2].abs() < 1e-3 && (front[0][0].abs() - 1.0).abs() < 1e-4, "{a} {b}: {:?}", front[0]);
            // a point is in one part or in the other
            for x in [-40.0f32, -1.0, 1.0, 40.0] {
                assert!(keeps(&order, 0, x, 0.0) != keeps(&order, 2, x, 0.0));
            }
            assert!(check_everywhere(&quads, &order) > 150);
        }
    }
}

#[test]
fn many_planes_that_cross_are_painted_with_the_nearest_on_top() {
    // three planes through one line, and one more that cuts them all
    let seen = perspective3d(500.0);
    let quads = [
        quad(mul3d(&seen, &turn_y(40.0))),
        quad(mul3d(&seen, &turn_y(-40.0))),
        quad(mul3d(&seen, &turn_y(5.0))),
        quad(mul3d(&seen, &mul3d(&translate3d(10.0, 15.0, 0.0), &rotate3d(1.0, 0.3, 0.0, 60.0)))),
    ];
    let order = paint_order(&quads, MAX_CUT);
    assert!(order.crossing && order.parts.len() > 4, "{:?}", planes(&order));
    assert!(check_everywhere(&quads, &order) > 500);
    // the same input, the same output (it can be kept)
    assert_eq!(order, paint_order(&quads, MAX_CUT));
    // planes far apart on screen are not looked at twice: a pair that does
    // not overlap does not count as crossing
    let apart = [quad(mul3d(&translate3d(-200.0, 0.0, 0.0), &turn_y(40.0))), quad(mul3d(&translate3d(200.0, 0.0, 0.0), &turn_y(-40.0)))];
    assert!(!paint_order(&apart, MAX_CUT).crossing);
}

#[test]
fn the_number_of_lines_and_parts_has_a_limit() {
    // 40 planes through one line: each one crosses all others
    let fan: Vec<Quad> = (0..40).map(|i| quad(turn_y(-80.0 + 4.0 * i as f32))).collect();
    for max_cut in [0, 1, 2, MAX_CUT, 9] {
        let order = paint_order(&fan, max_cut);
        assert!(order.crossing);
        let lines = |cut: &Option<Box<crate::effect::Cut>>| cut.as_ref().map_or(0, |c| c.iter().filter(|l| **l != NO_CUT).count());
        assert!(order.parts.iter().all(|p| lines(&p.cut) <= max_cut.min(MAX_CUT)), "at most {max_cut} lines");
        assert!(order.parts.len() <= MAX_PARTS + fan.len(), "{} parts", order.parts.len());
        // every plane is there
        for i in 0..fan.len() as u32 {
            assert!(order.parts.iter().any(|p| p.plane == i));
        }
        if max_cut == 0 {
            assert_eq!(order.parts.len(), fan.len(), "nothing is cut");
        }
    }
    // more planes than the limit: sorted by the middle, never cut
    let many: Vec<Quad> = (0..200).map(|i| quad(turn_y(-80.0 + 0.8 * i as f32))).collect();
    let order = paint_order(&many, MAX_CUT);
    assert!(!order.crossing && order.parts.len() == 200);
}

#[test]
fn a_plane_with_nothing_to_see_is_not_cut_and_cuts_nothing() {
    // seen from the side, an empty box, behind the eye, a matrix that is not finite
    let behind = mul3d(&perspective3d(100.0), &translate3d(0.0, 0.0, 300.0));
    let mut broken = IDENTITY3D;
    broken[0] = f32::NAN;
    let quads = [quad(turn_y(30.0)), quad(turn_y(90.0)), Quad { matrix: turn_y(-30.0), rect: [0.0; 4] }, quad(behind), quad(broken)];
    let order = paint_order(&quads, MAX_CUT);
    assert!(!order.crossing && order.parts.len() == 5 && order.parts.iter().all(|p| p.cut.is_none()));
    // with a plane that crosses the first one: only those two are in parts
    let mut quads = quads.to_vec();
    quads.push(quad(turn_y(-30.0)));
    let order = paint_order(&quads, MAX_CUT);
    assert!(order.crossing);
    assert_eq!(order.parts.len(), 7);
    assert!(order.parts.iter().filter(|p| p.cut.is_some()).all(|p| p.plane == 0 || p.plane == 5));
}
