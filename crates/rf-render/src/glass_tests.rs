//! Tests of the glass material's math (`glass.rs`) and of the CPU
//! renderer that uses it.

use crate::effect::{ColorMatrix, FilterOp, filter};
use crate::glass::{BAND, BLOOM_DEVICE, CAPSULE_BAND, BLOOM_WIDTH, DEPTH_RANGE, ETA, LENS_PER_EDGE, bloom, edge, FOOTPRINT, GLOW_LIGHT, Glass, GlassGlow, GlassShape, MAX_SHAPES, MIN_X, Numbers, Profile, SPREAD, bent, box_field, depth, field, fold_free, glow, half_plane_coverage, lights, pixel, profile, specular, smooth_union, surface, thickness};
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
fn the_profiles_rise_and_end_flat() {
    for kind in [Profile::Squircle, Profile::Circle, Profile::Concave, Profile::Lip] {
        // the slope is the derivative of the height
        for i in 1..99 {
            let x = i as f32 / 100.0;
            let e = 1e-3;
            let numeric = (profile(kind, x + e)[0] - profile(kind, x - e)[0]) / (2.0 * e);
            let [_, dh] = profile(kind, x);
            assert!((numeric - dh).abs() < 0.02 * (1.0 + dh.abs()), "{kind:?} at {x}: {numeric} and {dh}");
        }
        // flat at the end of the rim, and no jump to the flat middle
        let [end, slope] = profile(kind, 1.0);
        assert_eq!(slope, 0.0, "{kind:?}");
        assert!((profile(kind, 0.999)[0] - end).abs() < 1e-3 && profile(kind, 0.999)[1].abs() < 0.01, "{kind:?}");
        assert_eq!(profile(kind, 3.0), profile(kind, 1.0), "{kind:?}: beyond the rim it stays flat");
    }
    // the squircle: (1 - (1 - x)^4)^(1/4), from 0 to 1, rising all the way
    // with a slope that falls; steeper on the edge than the circle
    for (x, h) in [(0.5f32, (1.0f32 - 0.0625).powf(0.25)), (0.1, (1.0f32 - 0.6561).powf(0.25))] {
        assert!(near(profile(Profile::Squircle, x)[0], h), "{x}");
    }
    assert!(profile(Profile::Squircle, 0.0)[0] < 0.3 && near(profile(Profile::Squircle, 1.0)[0], 1.0));
    assert!(profile(Profile::Squircle, 0.05)[0] > profile(Profile::Circle, 0.05)[0]);
    let (mut h, mut s) = (0.0, f32::MAX);
    for i in 0..=100 {
        let [nh, ns] = profile(Profile::Squircle, i as f32 / 100.0);
        assert!(nh >= h && ns <= s, "{i}");
        (h, s) = (nh, ns);
    }
    // the bowl is high on the edge; the lip rises and falls back
    assert!(profile(Profile::Concave, 0.0)[0] > 0.9 && profile(Profile::Concave, 0.5)[1] < 0.0 && profile(Profile::Concave, 1.0)[0] == 0.0);
    assert!(profile(Profile::Lip, 0.2)[1] > 0.0 && profile(Profile::Lip, 0.8)[1] < 0.0 && profile(Profile::Lip, 0.4)[0] > 0.5);
}

#[test]
fn snell_bends_toward_the_normal() {
    // a flat surface does not bend; a steeper one bends more, but never
    // past the limit of an endless slope (90 degrees in, 41.8 out)
    assert_eq!(bent(0.0, ETA), 0.0);
    let limit = (90.0f32 - (1.0 / ETA).asin().to_degrees()).to_radians().tan();
    let mut last = 0.0;
    for i in 1..200 {
        let b = bent(i as f32 * 0.1, ETA);
        assert!(b > last && b < limit, "{i}: {b}");
        last = b;
    }
    // 45 degrees: out at asin(sin 45 / 1.5)
    let out = (std::f32::consts::FRAC_1_SQRT_2 / ETA).asin();
    assert!(near(bent(1.0, ETA), (std::f32::consts::FRAC_PI_4 - out).tan()));
    // a surface that falls bends the other way; a higher index bends more
    assert!(near(bent(-1.0, ETA), -bent(1.0, ETA)));
    assert!(bent(1.0, 1.6) > bent(1.0, 1.5) && bent(1.0, 1.5) > bent(1.0, 1.4));
}

#[test]
fn the_rim_bends_and_the_middle_is_clear() {
    let n = Glass { edge: Some(12.0), thickness: Some(14.0), ..one_box() }.numbers((0.0, 0.0), 1.0, true);
    let offset = |depth: f32| {
        let (_, s, path) = surface(&n, depth);
        bent(s, ETA) * path
    };
    // the flat middle: no bend at all
    for depth in [12.0, 13.0, 30.0] {
        assert_eq!(offset(depth), 0.0, "{depth}");
    }
    // the largest bend is close to the edge, then it falls all the way
    // to the end of the rim with no jump
    let steps: Vec<f32> = (0..=240).map(|i| offset(i as f32 * 0.05)).collect();
    let (top, most) = steps.iter().enumerate().fold((0, 0.0f32), |(i, m), (j, &v)| if v > m { (j, v) } else { (i, m) });
    assert!(top as f32 * 0.05 < 1.0 && most > 2.5 && most < 14.0, "{top} {most}");
    for pair in steps[top..].windows(2) {
        assert!(pair[1] <= pair[0] && pair[0] - pair[1] < 0.5, "{pair:?}");
    }
    assert!(offset(11.95) < 0.01);
    // glass-refraction scales it; no thickness or no rim: flat
    let half = Glass { refraction: 0.5, ..Glass { edge: Some(12.0), thickness: Some(14.0), ..one_box() } }.numbers((0.0, 0.0), 1.0, true);
    let (_, s, path) = surface(&half, 1.0);
    assert!(half.refraction == 0.5f32.min(n.refraction) && near(bent(s, ETA) * path, offset(1.0) * half.refraction / n.refraction));
    for flat in [Glass { thickness: Some(0.0), ..one_box() }, Glass { edge: Some(0.0), ..one_box() }] {
        let (_, s, _) = surface(&flat.numbers((0.0, 0.0), 1.0, true), 1.0);
        assert_eq!(s, 0.0);
    }
    // dispersion: blue bends more than green, green more than red
    let (_, s, _) = surface(&n, 1.0);
    assert!(bent(s, ETA * (1.0 + SPREAD * 0.5)) > bent(s, ETA) && bent(s, ETA) > bent(s, ETA * (1.0 - SPREAD * 0.5)));
}

#[test]
fn stripes_behind_a_pill_are_bent_inward_at_the_rim() {
    // a pill of 200 x 56 over vertical stripes 1 pixel wide; the backdrop
    // as it is (no blur), no lights, no tint
    let pill = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 200.0, 56.0), radii: [28.0; 4] }], highlight: 0.0, shade: 0.0, dispersion: 0.0, ..Glass::default() };
    let n = numbers(&pill);
    let boxes = pill.boxes((0.0, 0.0), 1.0);
    let stripe = |x: f32| if x.rem_euclid(2.0) < 1.0 { 0.0 } else { 1.0 };
    let seen = |x: f32| pixel(&n, &boxes, [x, 28.0], PLAIN, None, |shift| [stripe(x + shift[0]), (x + shift[0]) / 200.0, 0.0, 1.0], |_| [0.0; 4]).0;
    // the middle is unchanged
    for i in 0..400 {
        let x = n.edge + 0.1 + i as f32 * 0.4;
        if x > 200.0 - n.edge - 0.1 {
            break;
        }
        assert_eq!(seen(x)[0], stripe(x), "{x}");
    }
    // the rim shows what is further inside, never what is outside
    for i in 1..120 {
        let x = i as f32 * 0.1;
        assert!(seen(x)[1] * 200.0 >= x - 1e-3, "{x}");
    }
    // The rim is a lens: the outer pixels read far inside, the read never
    // goes back toward the edge (no fold), and it comes back to the pixel
    // itself at the end of the rim, so the rim spreads out what lies just
    // inside it (fewer stripes than are under it). Nearer the edge than
    // half a pixel the surface is the one half a pixel inside
    // (`FOOTPRINT`): the read is nearly the same way further in (the
    // samples across the pixel, `TAPS`, move a little with it), so the
    // steep squircle does not put a random part of the backdrop into a
    // pixel on the edge.
    let bend = |x: f32| seen(x)[1] * 200.0 - x;
    for x in [0.0, 0.1, 0.3, FOOTPRINT] {
        assert!((bend(x) - bend(FOOTPRINT)).abs() < 0.1, "{x}: {} {}", bend(x), bend(FOOTPRINT));
    }
    assert!(bend(FOOTPRINT) > 2.0, "{}", bend(FOOTPRINT));
    for i in 1..(n.edge * 4.0) as usize {
        let x = FOOTPRINT + i as f32 * 0.25;
        assert!(x + bend(x) >= x - 0.25 + bend(x - 0.25) - 1e-4, "{x}: {} {}", bend(x), bend(x - 0.25));
    }
    assert!(bend(n.edge - 0.5) < 0.5, "{}", bend(n.edge - 0.5));
    // (fewer stripes than are under it: the read moves less than the pixel)
    let read = |x: f32| seen(x)[1] * 200.0;
    assert!(read(n.edge) - read(1.0) < n.edge - 3.0, "{} {}", read(1.0), read(n.edge));
    // the same on the right side, mirrored
    assert!(seen(200.0 - 1.0)[1] * 200.0 < 199.0);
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
    glass.numbers((0.0, 0.0), 1.0, true)
}

fn one_box() -> Glass {
    Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 100.0, 60.0), radii: [20.0; 4] }], ..Glass::default() }
}

const PLAIN: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

#[test]
fn the_numbers_of_a_glass() {
    let glass = Glass { refraction: 0.5, edge: Some(12.0), thickness: Some(15.0), light: 90.0, tint: 0x80FF_8000, ..one_box() };
    let n = glass.numbers((0.0, 0.0), 2.0, true);
    // (the refraction is cut to what does not fold: this rim is narrow for 15 px of glass)
    let most = fold_free(Profile::Squircle, 15.0 / 12.0, ETA * (1.0 + SPREAD * 0.15));
    assert!(most < 0.5 && most > 0.3, "{most}");
    assert_eq!((n.edge, n.refraction, n.merge, n.profile), (24.0, most, 0.0, Profile::Squircle));
    assert!(near(n.light[0], 1.0) && near(n.light[1], 0.0), "light from the right: {:?}", n.light);
    // 45 degrees over the surface by default
    let d = std::f32::consts::FRAC_1_SQRT_2;
    assert!(near(n.light3[0], d) && near(n.light3[1], 0.0) && near(n.light3[2], d), "{:?}", n.light3);
    assert!(near(n.flat, 0.5f32.powi(6)));
    let above = Glass { elevation: 90.0, ..one_box() }.numbers((0.0, 0.0), 1.0, true);
    assert!(near(above.light3[2], 1.0) && near(above.flat, 1.0));
    // the thickness of the lens: set, or half of the rim
    assert_eq!(n.thickness, 30.0);
    assert_eq!(Glass { thickness: Some(5.0), ..one_box() }.numbers((0.0, 0.0), 2.0, true).thickness, 10.0);
    let big = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 400.0, 300.0), radii: [16.0; 4] }], ..Glass::default() };
    let tiny = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 10.0, 10.0), radii: [5.0; 4] }], ..Glass::default() };
    // (the circle of 10: its band, a quarter of its side)
    assert_eq!((numbers(&big).thickness, numbers(&tiny).thickness), (BAND * LENS_PER_EDGE, 2.5 * LENS_PER_EDGE));
    // the rim is never wider than the smallest corner
    let square = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 400.0, 300.0), radii: [16.0, 16.0, 3.0, 16.0] }], edge: Some(20.0), ..Glass::default() };
    assert_eq!(numbers(&square).edge, 3.0);
    assert!(near(n.tint[0], 1.0) && near(n.tint[1], 128.0 / 255.0) && n.tint[2] == 0.0 && near(n.tint[3], 128.0 / 255.0));
    // light from the top: up is -y
    let up = Glass { light: 0.0, ..one_box() }.numbers((0.0, 0.0), 1.0, true);
    assert!(near(up.light[0], 0.0) && near(up.light[1], -1.0));
    // a profile without dispersion
    assert_eq!((numbers(&glass).dispersion, glass.numbers((0.0, 0.0), 1.0, false).dispersion), (0.15, 0.0));
    // the rim is at most half of the smallest shape
    let small = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 100.0, 16.0), radii: [8.0; 4] }], edge: Some(12.0), ..Glass::default() };
    assert_eq!(numbers(&small).edge, 8.0);
    // radii are cut to half of the shorter side
    let b = Glass { shapes: vec![GlassShape { rect: Rect::new(5.0, 5.0, 40.0, 20.0), radii: [99.0, 4.0, 0.0, -3.0] }], ..Glass::default() }.boxes((1.0, 2.0), 2.0);
    assert_eq!(b, vec![[12.0, 14.0, 92.0, 54.0, 20.0, 8.0, 0.0, 0.0]]);
    // the box: the shapes, with the room a smooth union can add
    let two = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, 10.0, 10.0), radii: [0.0; 4] }, GlassShape { rect: Rect::new(30.0, 5.0, 10.0, 10.0), radii: [0.0; 4] }], merge: 8.0, ..Glass::default() };
    assert_eq!(two.bounds(), Rect::new(-4.0, -4.0, 48.0, 23.0));
    // shapes join when the gap is less than `merge`: twice that for the union
    assert_eq!(two.numbers((0.0, 0.0), 1.5, true).merge, 24.0);
    // and the bloom of the rim (at least `BLOOM_DEVICE`: at any scale)
    let out = numbers(&one_box()).bloom[2].max(BLOOM_DEVICE);
    assert_eq!(one_box().bounds(), Rect::new(-out, -out, 100.0 + 2.0 * out, 60.0 + 2.0 * out));
    assert_eq!(Glass { highlight: 0.0, ..one_box() }.bounds(), Rect::new(0.0, 0.0, 100.0, 60.0));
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
    let plain = Glass { highlight: 0.0, shade: 0.0, dispersion: 0.0, edge: Some(10.0), thickness: Some(8.0), ..one_box() };
    let n = numbers(&plain);
    // how far the rim reads inside, 2 pixels inside the edge
    let (_, s, path) = surface(&n, 2.0);
    let inside = |eta: f32| bent(s, eta) * path;
    assert!(inside(ETA) > 0.7, "{}", inside(ETA));
    // the middle: the backdrop as it is, the pixel all inside
    let (c, cover, _) = pixel(&n, &boxes, [50.5, 30.5], PLAIN, None, read_at([50.5, 30.5]), |_| [0.0; 4]);
    assert!(cover == 1.0 && near(c[0], 0.505) && c[3] == 1.0, "{c:?} {cover}");
    // outside: nothing
    assert_eq!(pixel(&n, &boxes, [120.5, 30.5], PLAIN, None, read_at([120.5, 30.5]), |_| [0.0; 4]).1, 0.0);
    // half a pixel on the left edge
    assert!(near(pixel(&n, &boxes, [0.0, 30.5], PLAIN, None, read_at([0.0, 30.5]), |_| [0.0; 4]).1, 0.5));
    // 2 pixels inside the left edge: read further right
    let (c, _, _) = pixel(&n, &boxes, [2.0, 30.5], PLAIN, None, read_at([2.0, 30.5]), |_| [0.0; 4]);
    assert!(near(c[0], (2.0 + inside(ETA)) / 100.0), "{c:?}");
    // and from the right edge to the left
    let (c, _, _) = pixel(&n, &boxes, [98.0, 30.5], PLAIN, None, read_at([98.0, 30.5]), |_| [0.0; 4]);
    assert!(near(c[0], (98.0 - inside(ETA)) / 100.0), "{c:?}");
    // dispersion: blue from further inside than green, red from less far
    let split = Glass { dispersion: 0.5, ..plain.clone() };
    // (more dispersion: the rim must not fold for blue, it bends less)
    let ns = numbers(&split);
    let split_inside = |eta: f32| {
        let (_, s, path) = surface(&ns, 2.0);
        bent(s, eta) * path
    };
    let (c, _, _) = pixel(&ns, &boxes, [2.0, 30.5], PLAIN, None, read_at([2.0, 30.5]), |_| [0.0; 4]);
    let red = split_inside(ETA * (1.0 - SPREAD * 0.5));
    let blue = split_inside(ETA * (1.0 + SPREAD * 0.5));
    assert!(near(c[0], (2.0 + red) / 100.0) && near(c[1], (2.0 + split_inside(ETA)) / 100.0) && near(c[2], (2.0 + blue) / 100.0), "{c:?}");
    assert!(c[2] > c[1] && c[1] > c[0]);
    // the colour matrix of the filter
    let (c, _, _) = pixel(&n, &boxes, [50.5, 30.5], PLAIN, Some(&ColorMatrix::invert(1.0)), read_at([50.5, 30.5]), |_| [0.0; 4]);
    assert!(near(c[0], 0.495), "{c:?}");
    // a shape twice as large on screen (the inverse halves): the same
    // place of the shape reads twice as far in device pixels
    let half = [0.5, 0.0, 0.0, 0.5];
    let (c, cover, _) = pixel(&n, &boxes, [2.0, 30.5], half, None, |shift| [shift[0] / 100.0, shift[1], 0.0, 1.0], |_| [0.0; 4]);
    assert!(cover == 1.0 && near(c[0], 2.0 * inside(ETA) / 100.0) && c[1] == 0.0, "{c:?}");
}

#[test]
fn a_pixel_on_the_edge_reads_the_surface_half_a_pixel_inside() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let lit = Glass { highlight: 1.0, shade: 0.5, ..one_box() };
    let n = numbers(&lit);
    let grey = |_: [f32; 2]| [0.5, 0.5, 0.5, 1.0];
    // pixels on the left edge, their centers from outside to a pixel
    // inside: the colour moves only a little from one to the next (each
    // is the mean of samples across it, `TAPS`), the coverage grows (so
    // an edge has no stairs)
    let (mut prev, _, _) = pixel(&n, &boxes, [-0.3, 30.5], PLAIN, None, grey, grey);
    let mut last = 0.0;
    for x in [-0.3, -0.2, -0.1, 0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7] {
        let (c, cover, _) = pixel(&n, &boxes, [x, 30.5], PLAIN, None, grey, grey);
        assert!((0..3).all(|i| (c[i] - prev[i]).abs() < 0.04) && cover >= last, "{x}: {c:?} {prev:?} {cover}");
        (prev, last) = (c, cover);
    }
    // a shape twice as large on screen: the same steps of a device pixel
    let half = [0.5, 0.0, 0.0, 0.5];
    let (a, _, _) = pixel(&n, &boxes, [0.1, 30.5], half, None, grey, grey);
    let (b, _, _) = pixel(&n, &boxes, [0.15, 30.5], half, None, grey, grey);
    assert!((0..3).all(|i| (a[i] - b[i]).abs() < 0.03), "{a:?} {b:?}");
}

#[test]
fn the_tint_keeps_text_readable() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let at = [50.5, 30.5];
    let over = |glass: &Glass, backdrop: f32| pixel(&numbers(glass), &boxes, at, PLAIN, None, |_| [backdrop, backdrop, backdrop, 1.0], |_| [0.0; 4]).0[0];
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
fn the_light_shines_where_the_surface_faces_it() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let gray = |glass: &Glass, q: [f32; 2]| pixel(&numbers(glass), &boxes, q, PLAIN, None, |_| [0.5, 0.5, 0.5, 1.0], |_| [0.0; 4]).0[0];
    // light from the top
    let lit = Glass { light: 0.0, highlight: 0.4, shade: 0.0, refraction: 0.0, ..one_box() };
    let (top, bottom, left, middle) = (gray(&lit, [50.0, 0.25]), gray(&lit, [50.0, 59.75]), gray(&lit, [0.25, 30.0]), gray(&lit, [50.0, 30.0]));
    assert!(top > bottom && bottom > left && left > middle && middle == 0.5, "{top} {bottom} {left} {middle}");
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
fn the_highlight_is_strongest_where_the_normal_faces_the_light() {
    // every normal of the rim, on 32 sides: the most light is on the side
    // that faces the light, and the specular is strongest where the normal
    // is nearest to halfway between the light and the eye
    for (angle, elevation) in [(0.0f32, 45.0f32), (-45.0, 30.0), (120.0, 60.0), (200.0, 20.0)] {
        let n = Glass { light: angle, elevation, highlight: 1.0, ..one_box() }.numbers((0.0, 0.0), 1.0, true);
        let l = n.light3;
        let h = {
            let v = [l[0], l[1], l[2] + 1.0];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / len, v[1] / len, v[2] / len]
        };
        let (mut most, mut most_facing) = (0.0f32, 0.0f32);
        let (mut best, mut best_h, mut nearest_h) = (0.0f32, 0.0f32, 0.0f32);
        for side in 0..32 {
            let a = side as f32 / 32.0 * std::f32::consts::TAU;
            let seen = [a.cos(), a.sin()];
            for i in 0..200 {
                let (x, s, _) = surface(&n, i as f32 * 0.06);
                let nz = 1.0 / (1.0 + s * s).sqrt();
                let normal = [s * seen[0] * nz, s * seen[1] * nz, nz];
                let light = lights(&n, normal, seen, x);
                if light > most {
                    (most, most_facing) = (light, seen[0] * n.light[0] + seen[1] * n.light[1]);
                }
                let to_h = normal[0] * h[0] + normal[1] * h[1] + normal[2] * h[2];
                let spec = specular(&n, normal);
                if spec > best {
                    (best, best_h) = (spec, to_h);
                }
                nearest_h = nearest_h.max(to_h);
            }
        }
        assert!(most_facing > 0.98, "{angle} {elevation}: the most light faces {most_facing}");
        assert!(best > 0.9 && best_h > nearest_h - 0.01, "{angle} {elevation}: {best} at {best_h}, nearest {nearest_h}");
    }
    // a low light shines nearer to the edge than a high one
    let peak = |elevation: f32| {
        let n = Glass { light: 0.0, elevation, highlight: 1.0, ..one_box() }.numbers((0.0, 0.0), 1.0, true);
        let at = |depth: f32| {
            let (_, s, _) = surface(&n, depth);
            let nz = 1.0 / (1.0 + s * s).sqrt();
            specular(&n, [0.0, -s * nz, nz])
        };
        (1..200).map(|i| i as f32 * 0.06).fold((0.0, f32::MIN), |(d, m), depth| if at(depth) > m { (depth, at(depth)) } else { (d, m) }).0
    };
    assert!(peak(20.0) < peak(45.0) && peak(45.0) < peak(70.0), "{} {} {}", peak(20.0), peak(45.0), peak(70.0));
    // the flat middle never shines, whatever the light
    for elevation in [0.0, 45.0, 90.0] {
        let n = Glass { elevation, highlight: 1.0, ..one_box() }.numbers((0.0, 0.0), 1.0, true);
        assert_eq!(lights(&n, [0.0, 0.0, 1.0], [1.0, 0.0], 1.0), 0.0);
    }
}

#[test]
fn a_glass_is_a_record_that_reads_what_is_behind_it() {
    // (for a GPU that keeps the filtered backdrop: `Glass::cache`)
    let scene_at = |under: u32, light: f32, elevation: f32, x: f32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 200.0, 100.0), 0.0, Fill::Solid(0xFF10_2030));
        dl.rect(Rect::new(20.0, 20.0, 30.0, 30.0), 0.0, Fill::Solid(under));
        dl.glass(Glass { shapes: vec![GlassShape { rect: Rect::new(x, 10.0, 80.0, 60.0), radii: [12.0; 4] }], filter: filter([FilterOp::Blur(4.0)]), light, elevation, cache: Some(7), ..Glass::default() });
        dl.rect(Rect::new(150.0, 70.0, 20.0, 20.0), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl
    };
    let scene = |under: u32, light: f32, x: f32| scene_at(under, light, 45.0, x);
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
    // and rises
    assert_eq!(update(&scene_at(0xFFFF_0000, 30.0, 70.0, 10.0)), (true, Some(false)));
    assert_eq!(update(&scene(0xFFFF_0000, 30.0, 10.0)), (true, Some(false)));
    // something under it changes
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 10.0)), (true, Some(true)));
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 10.0)), (false, Some(false)));
    // what is drawn right before it goes (a page that fades out under a
    // bar), and comes back: a change behind it
    let without = |x: f32| {
        let mut dl = scene(0xFF00_FF00, 30.0, x);
        dl.cmds.remove(1);
        dl
    };
    assert_eq!(update(&without(10.0)), (true, Some(true)));
    assert_eq!(update(&without(10.0)), (false, Some(false)));
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 10.0)), (true, Some(true)));
    // it moves: its own change is not a change behind it (who keeps the
    // backdrop compares the box)
    assert_eq!(update(&scene(0xFF00_FF00, 30.0, 60.0)), (true, Some(false)));
    // it comes and goes (its presence), and a glow grows in it: new
    // pixels, the same backdrop
    for presence in [0.2, 0.7, 1.0] {
        let mut dl = scene(0xFF00_FF00, 30.0, 60.0);
        for c in dl.cmds.iter_mut() {
            if let crate::Cmd::Glass(g) = c {
                g.presence = presence;
            }
        }
        assert_eq!(update(&dl), (true, Some(false)), "{presence}");
    }
    for strength in [0.3, 0.9, 0.0] {
        let mut dl = scene(0xFF00_FF00, 30.0, 60.0);
        for c in dl.cmds.iter_mut() {
            if let crate::Cmd::Glass(g) = c {
                g.glow = Some(GlassGlow { at: [90.0, 40.0], radius: 20.0 + strength * 50.0, strength });
            }
        }
        assert_eq!(update(&dl), (true, Some(false)), "{strength}");
    }
}

#[test]
fn a_glow_is_strongest_under_the_finger_and_ends_at_its_radius() {
    let g = [30.0, 30.0, 60.0, 0.8];
    assert!(near(glow(g, [30.0, 30.0]), 0.8));
    assert_eq!((glow(g, [90.0, 30.0]), glow(g, [30.0, 95.0]), glow([30.0, 30.0, 60.0, 0.0], [30.0, 30.0])), (0.0, 0.0, 0.0));
    let mut last = 1.0;
    for i in 0..=60 {
        let now = glow(g, [30.0 + i as f32, 30.0]);
        assert!(now <= last && now >= 0.0, "{i}: {now}");
        last = now;
    }
    // in a pixel: white light from inside, over a gray backdrop
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let gray = |_: [f32; 2]| [0.4, 0.4, 0.4, 1.0];
    let base = Glass { highlight: 0.0, shade: 0.0, dispersion: 0.0, ..one_box() };
    let touched = Glass { glow: Some(GlassGlow { at: [30.0, 30.0], radius: 60.0, strength: 1.0 }), ..base.clone() };
    let (plain, lit) = (numbers(&base), numbers(&touched));
    let more = |x: f32| pixel(&lit, &boxes, [x, 30.0], PLAIN, None, gray, |_| [0.0; 4]).0[0] - pixel(&plain, &boxes, [x, 30.0], PLAIN, None, gray, |_| [0.0; 4]).0[0];
    assert!(near(more(30.0), GLOW_LIGHT), "{}", more(30.0));
    assert!(more(30.0) > more(50.0) && more(50.0) > more(70.0) && more(70.0) > 0.0);
    assert_eq!(more(95.0), 0.0, "past the radius");
    // the glow moves with the glass and grows with the scale
    let mut moved = touched.clone();
    moved.move_by(5.0, -2.0);
    assert_eq!(moved.numbers((1.0, 1.0), 2.0, true).glow, [72.0, 58.0, 120.0, 1.0]);
    assert_eq!(numbers(&base).glow, [0.0; 4]);
}

#[test]
fn a_glass_that_is_not_there_is_the_backdrop_and_grows_with_its_presence() {
    let boxes = one_box().boxes((0.0, 0.0), 1.0);
    let touch = GlassGlow { at: [10.0, 30.0], radius: 80.0, strength: 1.0 };
    let full = Glass { tint: 0x80FF_FFFF, adapt: 0.5, highlight: 1.0, shade: 0.5, dispersion: 0.3, glow: Some(touch), ..one_box() };
    // the numbers that bend and light are scaled by the presence
    let (one, half) = (numbers(&full), numbers(&Glass { presence: 0.5, ..full.clone() }));
    assert!(near(half.refraction, one.refraction * 0.5) && near(half.highlight, one.highlight * 0.5) && near(half.shade, one.shade * 0.5) && near(half.glow[3], 0.5));
    assert_eq!((one.presence, half.presence), (1.0, 0.5));
    // the plain backdrop is a ramp; the filtered one (the blur) is dark
    let plain = |q: [f32; 2]| {
        move |shift: [f32; 2]| {
            let v = ((q[0] + shift[0]) / 100.0).clamp(0.0, 1.0);
            [v, 0.5, 1.0 - v, 1.0]
        }
    };
    let blurred = |_: [f32; 2]| [0.1, 0.1, 0.1, 1.0];
    let none = numbers(&Glass { presence: 0.0, ..full.clone() });
    for q in [[1.0, 30.0], [3.5, 30.0], [8.0, 12.0], [50.0, 30.0], [90.0, 50.0]] {
        let (c, cover, _) = pixel(&none, &boxes, q, PLAIN, None, blurred, plain(q));
        assert_eq!((c, cover), (plain(q)([0.0, 0.0]), 1.0), "{q:?}: the backdrop as it is");
    }
    // more presence, further from the backdrop: in the middle the blur
    // and a dark tint, on the rim the light
    let gray = |v: f32| move |_: [f32; 2]| [v, v, v, 1.0];
    let middle = Glass { tint: 0x8000_0000, glow: None, ..full.clone() };
    let rim = Glass { tint: 0, adapt: 0.0, shade: 0.0, highlight: 0.3, glow: None, ..full.clone() };
    for (glass, q, blur) in [(middle, [50.0, 30.0], 0.1), (rim, [1.5, 30.0], 0.4)] {
        let mut last = -1.0;
        for i in 0..=8 {
            let n = numbers(&Glass { presence: i as f32 / 8.0, ..glass.clone() });
            let (c, _, _) = pixel(&n, &boxes, q, PLAIN, None, gray(blur), gray(0.4));
            let away = (0..3).map(|k| (c[k] - 0.4).abs()).sum::<f32>();
            assert!(away > last, "{q:?} at {}: {away} after {last}", i as f32 / 8.0);
            last = away;
        }
        assert!(last > 0.003, "{q:?}: {last}");
    }
}

/// The smallest step of the read across the rim of `n`, for the index
/// `eta`, measured at `samples` points: below 0 the rim folds (the read
/// goes back toward the edge and shows a mirrored band).
fn least_step(n: &Numbers, eta: f32, samples: usize) -> f32 {
    let read = |depth: f32| {
        let (_, s, path) = surface(n, depth);
        depth + bent(s, eta) * path
    };
    let mut least = f32::MAX;
    let step = n.edge / samples as f32;
    for i in 0..samples {
        let depth = (i as f32 * step).max(MIN_X * n.edge);
        least = least.min((read(depth + step) - read(depth)) / step);
    }
    least
}

#[test]
fn the_rim_comes_from_the_shape_and_size_makes_depth() {
    let pill = |w: f32, h: f32| Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, w, h), radii: [h * 0.5; 4] }], ..Glass::default() };
    let panel = |w: f32, h: f32, r: f32| Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, w, h), radii: [r; 4] }], ..Glass::default() };
    // capsules and circles: a part of the radius, at least the band
    for (w, h) in [(90.0, 32.0), (400.0, 56.0), (52.0, 52.0), (200.0, 100.0)] {
        let n = numbers(&pill(w, h));
        let e = (h * 0.5 * CAPSULE_BAND).max(BAND.min(h * 0.25));
        assert!(near(n.edge, e) && near(n.thickness, e * LENS_PER_EDGE), "{w} x {h}: {} {}", n.edge, n.thickness);
    }
    // a dialog, a menu, a sidebar: a thin band, the same for every size
    for (w, h, r) in [(300.0, 160.0, 14.0), (220.0, 300.0, 30.0), (300.0, 600.0, 18.0)] {
        assert_eq!(numbers(&panel(w, h, r)).edge, BAND, "{w} x {h} r {r}");
    }
    // never wider than the corners, at most a quarter of the side: no
    // crease (square corners: no rim)
    assert_eq!(numbers(&panel(300.0, 160.0, 8.0)).edge, 8.0);
    assert_eq!(numbers(&panel(100.0, 24.0, 7.0)).edge, 6.0);
    assert_eq!(numbers(&panel(200.0, 120.0, 0.0)).edge, 0.0);
    // between: from the band to the rim of a capsule, with no jump
    let mut last = numbers(&panel(200.0, 80.0, 20.0)).edge;
    for i in 1..=40 {
        let e = numbers(&panel(200.0, 80.0, 20.0 + i as f32 * 0.5)).edge;
        assert!(e >= last - 1e-4 && e - last < 1.5, "radius {}: {last} then {e}", 20.0 + i as f32 * 0.5);
        last = e;
    }
    assert!(near(last, (40.0 * CAPSULE_BAND).max(BAND)), "{last}");
    assert_eq!(edge(80.0, 0.0), BAND);
    // larger glass is deeper (its blur and shadow), not a wider lens
    assert!(near(depth(12.0), 1.0));
    let looks: Vec<f32> = [24.0, 52.0, 300.0].iter().map(|&side| depth(thickness(side))).collect();
    assert!(looks[0] < looks[1] && looks[1] < looks[2], "{looks:?}");
    assert!(looks.iter().all(|d| (DEPTH_RANGE[0]..=DEPTH_RANGE[1]).contains(d)), "{looks:?}");
    // explicit values win
    let set = Glass { edge: Some(5.0), thickness: Some(3.0), ..pill(300.0, 600.0) };
    assert_eq!((numbers(&set).edge, numbers(&set).thickness), (5.0, 3.0));
    assert_eq!(thickness(16.0), 4.0);
    assert_eq!(thickness(400.0), 24.0);
}

/// The sharpest crease in the lit glass `n` of the one box `boxes[0]`
/// over a gray page, in a picture `w` x `h`: how much the luminance steps
/// or bends across the line from a corner inward (where two sides are as
/// near), as half the second difference of three pixels across it, and
/// where.
fn sharpest_ridge(n: &Numbers, boxes: &[[f32; 8]], w: usize, h: usize) -> (f32, [usize; 2]) {
    let mut lum = vec![f32::NAN; w * h];
    for y in 0..h {
        for x in 0..w {
            let (c, cover, _) = pixel(n, boxes, [x as f32 + 0.5, y as f32 + 0.5], PLAIN, None, |_| [0.5, 0.5, 0.5, 1.0], |_| [0.5, 0.5, 0.5, 1.0]);
            if cover >= 1.0 {
                lum[y * w + x] = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
            }
        }
    }
    let mut worst = (0.0f32, [0, 0]);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            // the corner's frame: `a` is seen from the center of its circle
            let b = &boxes[0];
            let d = [x as f32 + 0.5 - (b[0] + b[2]) * 0.5, y as f32 + 0.5 - (b[1] + b[3]) * 0.5];
            let r = b[4];
            let a = [d[0].abs() - (b[2] - b[0]) * 0.5 + r, d[1].abs() - (b[3] - b[1]) * 0.5 + r];
            // (the crease: a[0] = a[1] <= 0)
            if a[0] > 0.0 || a[1] > 0.0 || (a[0] - a[1]).abs() > 3.0 {
                continue;
            }
            let at = |dx: i32, dy: i32| lum[(y as i32 + dy) as usize * w + (x as i32 + dx) as usize];
            // across the line: it runs along (sign x, sign y)
            let (c, dx, dy) = (at(0, 0), d[0].signum() as i32, -d[1].signum() as i32);
            let (a, b) = (at(dx, dy), at(-dx, -dy));
            if a.is_nan() || b.is_nan() {
                continue;
            }
            // (a crease is a step or a kink across the line: the second difference)
            let ridge = (a + b - 2.0 * c).abs() * 0.5;
            if ridge > worst.0 {
                worst = (ridge, [x, y]);
            }
        }
    }
    worst
}

#[test]
fn no_shape_shows_a_crease() {
    // A crease is a sharp line inside the glass along a line from a corner
    // inward (four of them make a diamond). Every shape and size, with a
    // set rim much wider than the corners too, under a strong light from
    // the top (so the two sides of a corner differ): the light does not
    // step or bend across the line.
    const MOST: f32 = 0.03;
    for (w, h) in [(40.0, 40.0), (120.0, 44.0), (300.0, 64.0), (260.0, 160.0), (200.0, 400.0)] {
        for r in [0.0, 4.0, 10.0, 16.0, 30.0, 1000.0] {
            for edge in [None, Some(40.0)] {
                let glass = Glass { shapes: vec![GlassShape { rect: Rect::new(2.0, 2.0, w, h), radii: [r; 4] }], edge, highlight: 1.0, shade: 0.5, light: 0.0, ..Glass::default() };
                let (worst, at) = sharpest_ridge(&numbers(&glass), &glass.boxes((0.0, 0.0), 1.0), w as usize + 4, h as usize + 4);
                assert!(worst < MOST, "{w} x {h} r {r} edge {edge:?}: a crease at {at:?} ({worst})");
            }
        }
    }
    // (the test sees one: a rim wider than the corners, as glass had it)
    let glass = Glass { shapes: vec![GlassShape { rect: Rect::new(2.0, 2.0, 260.0, 160.0), radii: [10.0; 4] }], highlight: 1.0, shade: 0.5, light: 0.0, ..Glass::default() };
    let wide = Numbers { edge: 30.0, thickness: 48.0, ..numbers(&glass) };
    let (worst, _) = sharpest_ridge(&wide, &glass.boxes((0.0, 0.0), 1.0), 264, 164);
    assert!(worst > 2.0 * MOST, "the wide rim: {worst}");
}

#[test]
fn the_rim_blooms_into_the_glass_and_a_little_out() {
    let glass = Glass { shapes: vec![GlassShape { rect: Rect::new(10.0, 10.0, 200.0, 56.0), radii: [28.0; 4] }], highlight: 1.0, ..Glass::default() };
    let n = numbers(&glass);
    assert!(n.bloom[0] > 0.0 && n.bloom[1] >= BLOOM_WIDTH[0] && n.bloom[1] <= BLOOM_WIDTH[1] && near(n.bloom[2], n.bloom[1] * 0.5), "{:?}", n.bloom);
    // at least `BLOOM_DEVICE` device pixels into the glass, half of it out
    assert!(n.bloom[1] >= BLOOM_DEVICE && n.bloom[2] >= BLOOM_DEVICE * 0.5, "{:?}", n.bloom);
    // the glass draws its bloom around its shapes (room for it at any scale)
    let b = glass.bounds();
    let out = n.bloom[2].max(BLOOM_DEVICE);
    assert!(near(b.x, 10.0 - out) && near(b.width, 200.0 + 2.0 * out), "{b:?}");
    // the white falls off from the edge, inside and out, and ends at the reach
    assert!(near(bloom(n.bloom, 0.0), n.bloom[0]));
    assert!(bloom(n.bloom, 1.0) < bloom(n.bloom, 0.5) && bloom(n.bloom, -1.0) < bloom(n.bloom, -0.5));
    assert_eq!((bloom(n.bloom, n.bloom[1]), bloom(n.bloom, -n.bloom[2])), (0.0, 0.0));
    // a pixel just above the top edge (the light comes from the top left)
    // gets some white; one far out none; no light, no bloom
    let boxes = glass.boxes((0.0, 0.0), 1.0);
    let halo = |g: &Glass, y: f32| pixel(&numbers(g), &boxes, [110.0, y], PLAIN, None, |_| [0.5; 4], |_| [0.5; 4]).2;
    assert!(halo(&glass, 9.5) > 0.05, "{}", halo(&glass, 9.5));
    assert_eq!(halo(&glass, 4.0), 0.0);
    assert_eq!(halo(&Glass { highlight: 0.0, ..glass.clone() }, 9.5), 0.0);
    // the middle gets none
    let mid = |g: &Glass| pixel(&numbers(g), &boxes, [110.0, 38.0], PLAIN, None, |_| [0.5, 0.5, 0.5, 1.0], |_| [0.5; 4]).0[0];
    assert!(near(mid(&glass), mid(&Glass { highlight: 0.0, ..glass.clone() })));
}

#[test]
fn no_rim_folds_at_any_size_or_value() {
    // the auto rim, from a chip of 6 pixels to a panel of 800, every profile
    // and the most dispersion; and set rims much thinner than the glass
    for profile in [Profile::Squircle, Profile::Circle, Profile::Concave, Profile::Lip] {
        for side in [6.0, 10.0, 16.0, 24.0, 32.0, 44.0, 64.0, 100.0, 200.0, 800.0] {
            for (edge, thick) in [(None, None), (Some(2.0), Some(24.0)), (Some(4.0), None), (Some(30.0), Some(2.0))] {
                for spread in [0.0, 1.0] {
                    let g = Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, side * 2.0, side), radii: [0.0; 4] }], profile, edge, thickness: thick, dispersion: spread, ..Glass::default() };
                    let n = numbers(&g);
                    if n.edge <= 0.0 {
                        continue;
                    }
                    for eta in [ETA * (1.0 - SPREAD * spread), ETA, ETA * (1.0 + SPREAD * spread)] {
                        let least = least_step(&n, eta, 4000);
                        assert!(least >= 0.0, "{profile:?} side {side} edge {edge:?} thickness {thick:?} dispersion {spread}: the read steps back by {least}");
                    }
                }
            }
        }
    }
    // the limit: 1 for a rim that is wide enough, less for a thin one
    assert_eq!(fold_free(Profile::Circle, 0.5, ETA), 1.0);
    assert_eq!(fold_free(Profile::Concave, 8.0, ETA), 1.0);
    assert!(fold_free(Profile::Squircle, 2.0, ETA) < fold_free(Profile::Squircle, 1.0, ETA));
    assert!(fold_free(Profile::Squircle, 1.0, ETA * 1.3) < fold_free(Profile::Squircle, 1.0, ETA));
}

#[test]
fn the_colour_next_to_a_large_glass_spills_onto_its_rim() {
    use crate::glass::{SPILL_AUTO, SPILL_REACH, SPILL_SIZE, spill_stats, spill_weight};
    let panel = |w: f32, spill: Option<f32>| Glass { shapes: vec![GlassShape { rect: Rect::new(0.0, 0.0, w, 200.0), radii: [16.0; 4] }], highlight: 0.0, shade: 0.0, dispersion: 0.0, refraction: 0.0, spill, ..Glass::default() };
    // auto: a large glass (a sidebar) spills, a small one (a button) not
    assert_eq!(panel(SPILL_SIZE, None).spill_amount(), SPILL_AUTO);
    assert_eq!(panel(SPILL_SIZE - 1.0, None).spill_amount(), 0.0);
    assert_eq!(panel(40.0, Some(0.7)).spill_amount(), 0.7);
    assert_eq!(panel(160.0, Some(0.0)).reach(), 0.0);
    let big = panel(160.0, None);
    assert_eq!(big.reach(), SPILL_REACH * thickness(160.0));
    assert_eq!(numbers(&big).spill, [SPILL_AUTO, big.reach()]);
    assert_eq!(numbers(&Glass { presence: 0.5, ..big.clone() }).spill[0], SPILL_AUTO * 0.5);
    // the weight: most on the edge, none from the reach on, none for gray
    let red = [1.0, 0.1, 0.1];
    let w = |depth: f32| spill_weight([0.5, 20.0], depth, red);
    assert!(near(w(0.0), 0.5 * 0.9) && w(5.0) > w(10.0) && w(10.0) > 0.0 && w(20.0) == 0.0 && w(30.0) == 0.0);
    assert_eq!(spill_weight([0.5, 20.0], 0.0, [0.7, 0.7, 0.7]), 0.0);
    assert_eq!(spill_weight([0.0, 20.0], 0.0, red), 0.0);
    // a red block left of the glass, a white page elsewhere
    let page = |x: f32| if x < 0.0 { [1.0, 0.0, 0.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
    let rim = |glass: &Glass, q: [f32; 2]| {
        let n = numbers(glass);
        let boxes = glass.boxes((0.0, 0.0), 1.0);
        pixel(&n, &boxes, q, PLAIN, None, move |s| page(q[0] + s[0]), |_| [0.0; 4]).0
    };
    // the left rim of the large glass turns red; its right rim, next to
    // the white page, and its middle stay white
    let left = rim(&big, [1.5, 100.0]);
    assert!(left[0] > 0.99 && left[1] < 0.9 && left[2] < 0.9, "{left:?}");
    assert_eq!(rim(&big, [158.5, 100.0]), [1.0; 4]);
    assert_eq!(rim(&big, [80.0, 100.0]), [1.0; 4]);
    // a small glass next to the same red block: no spill
    let small = panel(40.0, None);
    assert_eq!(numbers(&small).spill, [0.0; 2]);
    assert_eq!(rim(&small, [1.5, 100.0]), [1.0; 4]);
    // the colour around for the shadow: red on one side, the white page on
    // three; the red counts the most, as it is colourful
    let around = spill_stats([0.0, 0.0, 160.0, 200.0], 10.0, |p| page(p[0]));
    assert!(around[0] > 0.99 && around[1] < 0.1 && around[3] > 0.2 && around[3] < 0.3, "{around:?}");
    let gray = spill_stats([0.0, 0.0, 160.0, 200.0], 10.0, |_| [0.5, 0.5, 0.5, 1.0]);
    assert!(gray[3] == 0.0 && near(gray[0], 0.5), "{gray:?}");
}

#[test]
fn a_glass_that_spills_reads_the_colour_around_it() {
    // (for a GPU that keeps the filtered backdrop: a change next to a
    // glass that spills is a change behind it)
    let scene = |spill: Option<f32>, next: u32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 400.0, 300.0), 0.0, Fill::Solid(0xFFFF_FFFF));
        dl.rect(Rect::new(20.0, 40.0, 30.0, 200.0), 0.0, Fill::Solid(next));
        dl.glass(Glass { shapes: vec![GlassShape { rect: Rect::new(60.0, 30.0, 200.0, 220.0), radii: [18.0; 4] }], filter: filter([FilterOp::Blur(4.0)]), cache: Some(5), spill, ..Glass::default() });
        dl
    };
    let view = crate::damage::View { size: (400, 300), scale: 1.0, clear: 0 };
    for (spill, changes) in [(None, true), (Some(0.0), false)] {
        let mut tracker = DamageTracker::new();
        let mut update = |dl: &DisplayList| {
            tracker.update(dl, view, &mut crate::damage::LooseText(1.0));
            tracker.backdrop_changed(5)
        };
        update(&scene(spill, 0xFFFF_0000));
        assert_eq!(update(&scene(spill, 0xFF00_00FF)), Some(changes), "{spill:?}");
    }
}
