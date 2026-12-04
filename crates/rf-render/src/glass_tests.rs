//! Tests of the glass material's math (`glass.rs`) and of the CPU
//! renderer that uses it.

use crate::effect::{ColorMatrix, FilterOp, filter};
use crate::glass::{Glass, GlassShape, MAX_SHAPES, Numbers, bend, box_field, field, half_plane_coverage, pixel, smooth_union};
use crate::{DamageTracker, DisplayList, Fill, Rect};

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// A box of 100 x 60 at (10, 20) with corners of 0, 10, 20 and 30 pixels.
const BOX: [f32; 8] = [10.0, 20.0, 110.0, 80.0, 0.0, 10.0, 20.0, 30.0];

#[test]
fn the_distance_to_a_rounded_box() {
    // the middle: half of the shorter side inside, and the nearest edge
    // is above or below
    let f = box_field([60.0, 50.0], &BOX);
    assert!(near(f[0], -30.0) && f[1] == 0.0 && f[2].abs() == 1.0, "{f:?}");
    // on the four edges, and the way out of each
    for (q, n) in [([10.0, 50.0], [-1.0, 0.0]), ([110.0, 50.0], [1.0, 0.0]), ([60.0, 20.0], [0.0, -1.0]), ([60.0, 80.0], [0.0, 1.0])] {
        let f = box_field(q, &BOX);
        assert!(near(f[0], 0.0) && [f[1], f[2]] == n, "{q:?}: {f:?}");
    }
    // 5 pixels outside the right edge, 5 pixels inside the left one
    assert!(near(box_field([115.0, 50.0], &BOX)[0], 5.0));
    assert!(near(box_field([15.0, 50.0], &BOX)[0], -5.0));
    // the square corner (top left): the distance to the point of the corner
    let f = box_field([7.0, 16.0], &BOX);
    assert!(near(f[0], 5.0) && near(f[1], -0.6) && near(f[2], -0.8), "{f:?}");
    // the round corners: the distance to the circle, along its radius
    for (corner, radius, dir) in [([110.0, 20.0], 10.0, [1.0, -1.0]), ([110.0, 80.0], 20.0, [1.0, 1.0]), ([10.0, 80.0], 30.0, [-1.0, 1.0])] {
        let center = [corner[0] - dir[0] * radius, corner[1] - dir[1] * radius];
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        // on the circle, then 3 pixels outside it and 3 pixels inside
        for d in [0.0, 3.0, -3.0] {
            let q = [center[0] + dir[0] * diagonal * (radius + d), center[1] + dir[1] * diagonal * (radius + d)];
            let f = box_field(q, &BOX);
            assert!(near(f[0], d) && near(f[1], dir[0] * diagonal) && near(f[2], dir[1] * diagonal), "{corner:?} {d}: {f:?}");
        }
        // the corner of the box itself is outside the circle
        assert!(near(box_field(corner, &BOX)[0], radius * (std::f32::consts::SQRT_2 - 1.0)));
    }
}

#[test]
fn the_direction_has_the_length_one_and_follows_the_distance() {
    // The direction is the slope of the distance: a small step along it
    // changes the distance by the step. For a plain union everywhere; for
    // a smooth one next to the edge, where the pixels are shaded.
    let shapes = [BOX, [100.0, 60.0, 180.0, 140.0, 40.0, 40.0, 40.0, 40.0], [150.0, 10.0, 190.0, 50.0, 20.0, 20.0, 20.0, 20.0]];
    let mut on_the_edge = 0;
    for k in [0.0, 24.0, 60.0] {
        for i in 0..5000 {
            let (x, y) = ((i % 100) as f32 * 2.1 - 5.0, (i / 100) as f32 * 3.3 - 5.0);
            let f = field(&shapes, k, [x, y]);
            assert!(near(f[1].hypot(f[2]), 1.0), "{x} {y}: {f:?}");
            if k > 0.0 && f[0].abs() > 1.5 {
                continue;
            }
            on_the_edge += (k > 0.0) as u32;
            let e = 0.01;
            let ahead = field(&shapes, k, [x + f[1] * e, y + f[2] * e]);
            let slope = (ahead[0] - f[0]) / e;
            // (0: on a line where two edges are as near, the direction jumps)
            assert!((slope - 1.0).abs() < 0.35 || slope.abs() < 0.2, "k {k} at {x} {y}: {} then {}", f[0], ahead[0]);
        }
    }
    assert!(on_the_edge > 200, "{on_the_edge}");
}

#[test]
fn a_smooth_union_joins_shapes_that_are_close() {
    let (a, b) = ([5.0, 1.0, 0.0], [3.0, 0.0, 1.0]);
    // no reach: the nearer shape
    assert_eq!(smooth_union(a, b, 0.0), b);
    assert_eq!(smooth_union(b, a, 0.0), b);
    // further apart than the reach: the nearer shape too
    assert_eq!(smooth_union(a, b, 2.0), b);
    assert_eq!(smooth_union(b, a, 1.5), b);
    // the same distance: a quarter of the reach closer, between the two directions
    let f = smooth_union([4.0, 1.0, 0.0], [4.0, 0.0, 1.0], 8.0);
    assert!(near(f[0], 2.0) && near(f[1], 0.5) && near(f[2], 0.5), "{f:?}");
    // never further than the nearer shape, never more than a quarter of the reach closer
    for (da, db, k) in [(1.0, 2.0, 4.0), (-3.0, 5.0, 10.0), (0.0, 0.5, 1.0), (7.0, 7.5, 30.0)] {
        let d = smooth_union([da, 1.0, 0.0], [db, 0.0, 1.0], k)[0];
        assert!(d <= da.min(db) + 1e-5 && d >= da.min(db) - k * 0.25 - 1e-5, "{da} {db} {k}: {d}");
        // the order of the two does not count
        assert!(near(d, smooth_union([db, 0.0, 1.0], [da, 1.0, 0.0], k)[0]));
    }
}

#[test]
fn two_shapes_flow_together_and_part() {
    // two boxes of 40 x 40 with a gap between them: the point in the
    // middle of the gap
    let pair = |gap: f32| [[0.0, 0.0, 40.0, 40.0, 12.0, 12.0, 12.0, 12.0], [40.0 + gap, 0.0, 80.0 + gap, 40.0, 12.0, 12.0, 12.0, 12.0]];
    // (the number of the union itself: `field` divides it by its slope,
    // which is 0 in the middle between two shapes)
    let middle = |gap: f32, k: f32| {
        let q = [40.0 + gap * 0.5, 20.0];
        let d = smooth_union(box_field(q, &pair(gap)[0]), box_field(q, &pair(gap)[1]), k)[0];
        assert_eq!(d < 0.0, field(&pair(gap), k, q)[0] < 0.0, "inside or outside, for the field too");
        d
    };
    // a plain union: outside at once
    assert!(near(middle(6.0, 0.0), 3.0));
    // with a reach of 24 the gap of 6 is closed (3 - 24 / 4), ...
    assert!(near(middle(6.0, 24.0), -3.0));
    // ... a gap of 12 is just on the edge, and a wider one is open
    assert!(near(middle(12.0, 24.0), 0.0));
    assert!(middle(20.0, 24.0) > 0.0);
    // far from the other shape a shape is what it is alone
    assert!(near(field(&pair(60.0), 24.0, [-5.0, 20.0])[0], 5.0));
    assert!(near(field(&pair(60.0), 24.0, [20.0, 3.0])[0], -3.0));
    // the distance grows evenly while they move apart: no jump
    let mut last = middle(0.0, 24.0);
    for step in 1..=96 {
        let d = middle(step as f32 * 0.5, 24.0);
        assert!(d > last && d - last < 0.3, "gap {}: {last} then {d}", step as f32 * 0.5);
        last = d;
    }
}

#[test]
fn the_rim_bends_and_the_middle_is_clear() {
    assert_eq!(bend(0.0, 12.0), 1.0);
    assert_eq!(bend(12.0, 12.0), 0.0);
    assert_eq!(bend(40.0, 12.0), 0.0);
    assert!(near(bend(6.0, 12.0), 0.25));
    // outside the shape it does not grow, and no rim bends nothing
    assert_eq!(bend(-3.0, 12.0), 1.0);
    assert_eq!(bend(3.0, 0.0), 0.0);
    // it falls all the way, and ends with no kink
    let mut last = 1.0;
    for i in 1..=120 {
        let b = bend(i as f32 * 0.1, 12.0);
        assert!(b < last, "{i}");
        last = b;
    }
    assert!(bend(11.9, 12.0) < 1e-4);
}

#[test]
fn the_coverage_of_a_pixel_on_an_edge() {
    // an edge along the pixel grid
    assert!(near(half_plane_coverage([1.0, 0.0], 0.0), 0.5));
    assert!(near(half_plane_coverage([1.0, 0.0], 0.25), 0.75));
    assert!(near(half_plane_coverage([0.0, 1.0], -0.5), 0.0));
    assert!(near(half_plane_coverage([1.0, 0.0], 3.0), 1.0));
    // a diagonal through the center, and through a corner
    let d = std::f32::consts::FRAC_1_SQRT_2;
    assert!(near(half_plane_coverage([d, d], 0.0), 0.5));
    assert!(near(half_plane_coverage([d, d], d), 1.0));
    assert!(near(half_plane_coverage([d, d], -d), 0.0));
}

fn numbers(glass: &Glass) -> Numbers {
    glass.numbers(1.0, true)
}

fn one_box() -> Glass {
    Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 100.0, 60.0), radii: [20.0; 4] }], ..Glass::default() }
}

const PLAIN: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

#[test]
fn the_numbers_of_a_glass() {
    let glass = Glass { refraction: 0.5, edge: 12.0, light: 90.0, tint: 0x80FF_8000, ..one_box() };
    let n = glass.numbers(2.0, true);
    assert_eq!((n.edge, n.refraction, n.rim, n.merge), (24.0, 12.0, 3.0, 0.0));
    assert!(near(n.light[0], 1.0) && near(n.light[1], 0.0), "light from the right: {:?}", n.light);
    assert!(near(n.tint[0], 1.0) && near(n.tint[1], 128.0 / 255.0) && n.tint[2] == 0.0 && near(n.tint[3], 128.0 / 255.0));
    // light from the top: up is -y
    let up = Glass { light: 0.0, ..one_box() }.numbers(1.0, true);
    assert!(near(up.light[0], 0.0) && near(up.light[1], -1.0));
    // a profile without dispersion
    assert_eq!((numbers(&glass).dispersion, glass.numbers(1.0, false).dispersion), (0.15, 0.0));
    // the rim is at most half of the smallest shape
    let small = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 100.0, 16.0), radii: [8.0; 4] }], edge: 12.0, ..Glass::default() };
    assert_eq!(numbers(&small).edge, 8.0);
    // radii are cut to half of the shorter side
    let b = Glass { shapes: vec![GlassShape { rect: Rect::new(5.0, 5.0, 40.0, 20.0), radii: [99.0, 4.0, 0.0, -3.0] }], ..Glass::default() }.boxes((1.0, 2.0), 2.0);
    assert_eq!(b, vec![[12.0, 14.0, 92.0, 54.0, 20.0, 8.0, 0.0, 0.0]]);
    // the box: the shapes, with the room a smooth union can add
    let two = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 10.0, 10.0), radii: [0.0; 4] }, GlassShape { rect: Rect::new(30.0, 5.0, 10.0, 10.0), radii: [0.0; 4] }], merge: 8.0, ..Glass::default() };
    assert_eq!(two.bounds(), Rect::new(-4.0, -4.0, 48.0, 23.0));
    // shapes join when the gap is less than `merge`: twice that for the union
    assert_eq!(two.numbers(1.5, true).merge, 24.0);
    assert_eq!(one_box().bounds(), Rect::new(0.0, 0.0, 100.0, 60.0));
    assert!(Glass::default().bounds().is_empty());
    // more shapes than can be drawn
    let many = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 10.0, 10.0), radii: [0.0; 4] }; MAX_SHAPES + 4], ..Glass::default() };
    assert_eq!(many.boxes((0.0, 0.0), 1.0).len(), MAX_SHAPES);
}

#[test]
fn a_pixel_of_glass() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    // the backdrop: darker to the right, so a read further inside shows
    let read_at = |q: [f32; 2]| {
        move |shift: [f32; 2]| {
            let v = ((q[0] + shift[0]) / 100.0).clamp(0.0, 1.0);
            [v, v, v, 1.0]
        }
    };
    let plain = Glass { highlight: 0.0, shade: 0.0, dispersion: 0.0, refraction: 0.5, edge: 10.0, ..one_box() };
    let n = numbers(&plain);
    // the middle: the backdrop as it is, the pixel all inside
    let (c, cover) = pixel(&n, &boxes, [50.5, 30.5], PLAIN, None, read_at([50.5, 30.5]));
    assert!(cover == 1.0 && near(c[0], 0.505) && c[3] == 1.0, "{c:?} {cover}");
    // outside: nothing
    assert_eq!(pixel(&n, &boxes, [120.5, 30.5], PLAIN, None, read_at([120.5, 30.5])).1, 0.0);
    // half a pixel on the left edge
    assert!(near(pixel(&n, &boxes, [0.0, 30.5], PLAIN, None, read_at([0.0, 30.5])).1, 0.5));
    // 2 pixels inside the left edge: read 0.5 * 10 * (1 - 2 / 10)^2 = 3.2 pixels further inside
    let (c, _) = pixel(&n, &boxes, [2.0, 30.5], PLAIN, None, read_at([2.0, 30.5]));
    assert!(near(c[0], 0.052), "{c:?}");
    // and from the right edge to the left
    let (c, _) = pixel(&n, &boxes, [98.0, 30.5], PLAIN, None, read_at([98.0, 30.5]));
    assert!(near(c[0], 0.948), "{c:?}");
    // dispersion: red from further inside than green, blue from less far
    let split = Glass { dispersion: 0.5, ..plain.clone() };
    let (c, _) = pixel(&numbers(&split), &boxes, [2.0, 30.5], PLAIN, None, read_at([2.0, 30.5]));
    assert!(near(c[0], 0.068) && near(c[1], 0.052) && near(c[2], 0.036), "{c:?}");
    // the colour matrix of the filter
    let (c, _) = pixel(&n, &boxes, [50.5, 30.5], PLAIN, Some(&ColorMatrix::invert(1.0)), read_at([50.5, 30.5]));
    assert!(near(c[0], 0.495), "{c:?}");
    // a shape twice as large on screen (the inverse halves): the same
    // place of the shape reads twice as far in device pixels
    let half = [0.5, 0.0, 0.0, 0.5];
    let (c, cover) = pixel(&n, &boxes, [2.0, 30.5], half, None, |shift| [shift[0] / 100.0, shift[1], 0.0, 1.0]);
    assert!(cover == 1.0 && near(c[0], 0.064) && c[1] == 0.0, "{c:?}");
}

#[test]
fn the_tint_keeps_text_readable() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let at = [50.5, 30.5];
    let over = |glass: &Glass, backdrop: f32| pixel(&numbers(glass), &boxes, at, PLAIN, None, |_| [backdrop, backdrop, backdrop, 1.0]).0[0];
    let base = Glass { highlight: 0.0, shade: 0.0, ..one_box() };
    // no tint: the backdrop
    assert!(near(over(&base, 0.2), 0.2));
    // a white tint of 25%
    let white = Glass { tint: 0x40FF_FFFF, ..base.clone() };
    assert!(near(over(&white, 0.0), 64.0 / 255.0) && near(over(&white, 1.0), 1.0));
    // that adapts: much stronger over a dark backdrop, the same over a light one
    let adapt = Glass { adapt: 0.6, ..white.clone() };
    assert!(near(over(&adapt, 0.0), 64.0 / 255.0 + 0.6) && near(over(&adapt, 1.0), 1.0));
    // so the glass is light whatever is behind it: dark text stays readable
    for backdrop in [0.0, 0.25, 0.5, 0.75, 1.0] {
        assert!(over(&adapt, backdrop) > 0.75, "{backdrop}: {}", over(&adapt, backdrop));
    }
    // and a dark tint keeps the glass dark for light text
    let dark = Glass { tint: 0x4000_0000, adapt: 0.6, ..base };
    for backdrop in [0.0, 0.25, 0.5, 0.75, 1.0] {
        assert!(over(&dark, backdrop) < 0.25, "{backdrop}: {}", over(&dark, backdrop));
    }
}

#[test]
fn the_light_draws_a_line_on_the_edge() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let gray = |glass: &Glass, q: [f32; 2]| pixel(&numbers(glass), &boxes, q, PLAIN, None, |_| [0.5, 0.5, 0.5, 1.0]).0[0];
    // light from the top
    let lit = Glass { light: 0.0, highlight: 1.0, shade: 0.0, refraction: 0.0, ..one_box() };
    let (top, bottom, left, middle) = (gray(&lit, [50.0, 0.25]), gray(&lit, [50.0, 59.75]), gray(&lit, [0.25, 30.0]), gray(&lit, [50.0, 30.0]));
    assert!(top > bottom && bottom > left && left > middle && middle == 0.5, "{top} {bottom} {left} {middle}");
    // the line is thin: gone 1.5 pixels inside, but for the soft glow of the lit rim
    assert!(gray(&lit, [0.25, 30.0]) > gray(&lit, [2.0, 30.0]) && gray(&lit, [2.0, 30.0]) == 0.5);
    // no highlight: flat
    let flat = Glass { highlight: 0.0, ..lit.clone() };
    assert_eq!(gray(&flat, [50.0, 0.25]), 0.5);
    // the light turned to the bottom lights the bottom edge
    let below = Glass { light: 180.0, ..lit.clone() };
    assert!(gray(&below, [50.0, 59.75]) > gray(&below, [50.0, 0.25]));
    // the shade: the rim away from the light is the darkest
    let thick = Glass { light: 0.0, highlight: 0.0, shade: 0.5, refraction: 0.0, ..one_box() };
    let (top, bottom) = (gray(&thick, [50.0, 1.0]), gray(&thick, [50.0, 59.0]));
    assert!(bottom < top && top < 0.5 && gray(&thick, [50.0, 30.0]) == 0.5, "{top} {bottom}");
}

#[test]
fn a_glass_is_a_record_that_reads_what_is_behind_it() {
    // (for a GPU that keeps the filtered backdrop: `Glass::cache`)
    let scene = |under: u32, light: f32, x: f32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 200.0, 100.0), 0.0, Fill::Solid(0xFF10_2030));
        dl.rect(Rect::new(20.0, 20.0, 30.0, 30.0), 0.0, Fill::Solid(under));
        dl.glass(Glass { shapes: vec![GlassShape { rect: Rect::new(x, 10.0, 80.0, 60.0), radii: [12.0; 4] }], filter: filter([FilterOp::Blur(4.0)]), light, cache: Some(7), ..Glass::default() });
        dl.rect(Rect::new(150.0, 70.0, 20.0, 20.0), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl
    };
    let view = crate::damage::View { size: (200, 100), scale: 1.0, clear: 0 };
    let mut tracker = DamageTracker::new();
    let mut update = |dl: &DisplayList| {
        let damaged = !tracker.update(dl, view, &mut crate::damage::LooseText(1.0)).is_empty();
        (damaged, tracker.backdrop_changed(7))
    };
    update(&scene(0xFFFF_0000, -45.0, 10.0));
    // the same frame: nothing
    assert_eq!(update(&scene(0xFFFF_0000, -45.0, 10.0)), (false, Some(false)));
    // the light turns: new pixels, but what the glass reads is the same
    assert_eq!(update(&scene(0xFFFF_0000, 30.0, 10.0)), (true, Some(false)));
    // something under it changes
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 10.0)), (true, Some(true)));
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 10.0)), (false, Some(false)));
    // it moves: its own change is not a change behind it (who keeps the
    // backdrop compares the box)
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 60.0)), (true, Some(false)));
}
