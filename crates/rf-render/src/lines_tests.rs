use super::*;

fn pieces(points: &[[f32; 2]], closed: bool, style: &LineStyle) -> Vec<Piece> {
    let mut verbs: Vec<PathVerb> = points.iter().enumerate().map(|(i, p)| if i == 0 { PathVerb::MoveTo(p[0], p[1]) } else { PathVerb::LineTo(p[0], p[1]) }).collect();
    if closed {
        verbs.push(PathVerb::Close);
    }
    let mut poly = Polylines::default();
    assert!(poly.from_path(&verbs, &crate::IDENTITY));
    let mut out = Vec::new();
    poly.each_piece(style, |p| out.push(p));
    out
}

/// The coverage of each pixel of a `w x h` area, summed over the pieces.
fn cover(pieces: &[Piece], style: &LineStyle, w: usize, h: usize) -> Vec<f32> {
    let mut c = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            for p in pieces {
                c[y * w + x] += coverage([x as f32 + 0.5, y as f32 + 0.5], p, style.half_width, style.miter_limit);
            }
        }
    }
    c
}

#[test]
fn a_line_on_the_pixel_grid_covers_whole_pixels() {
    let style = LineStyle::new(2.0, LineJoin::Round, LineCap::Butt, 4.0);
    let c = cover(&pieces(&[[2.0, 5.0], [18.0, 5.0]], false, &style), &style, 20, 10);
    for x in 2..18 {
        assert_eq!([c[3 * 20 + x], c[4 * 20 + x], c[5 * 20 + x], c[6 * 20 + x]], [0.0, 1.0, 1.0, 0.0], "column {x}");
    }
    assert_eq!(c[4 * 20 + 1], 0.0, "butt cap: nothing before the start");
    // one pixel wide on the middle of a row: that row only
    let thin = LineStyle::new(1.0, LineJoin::Round, LineCap::Butt, 4.0);
    let c = cover(&pieces(&[[2.0, 5.5], [18.0, 5.5]], false, &thin), &thin, 20, 10);
    assert_eq!([c[4 * 20 + 9], c[5 * 20 + 9], c[6 * 20 + 9]], [0.0, 1.0, 0.0]);
}

#[test]
fn every_pixel_is_drawn_by_one_piece_at_most() {
    // sharp turns, every join: the sum never passes 1 (pieces that are not
    // neighbors stay apart here: where they meet, a line crosses itself)
    let zigzag: Vec<[f32; 2]> = (0..20).map(|i| [5.0 + i as f32 * 8.0, if i % 2 == 0 { 4.0 } else { 30.0 + (i % 5) as f32 }]).collect();
    for join in [LineJoin::Round, LineJoin::Miter, LineJoin::Bevel] {
        for width in [0.5, 1.0, 3.0, 7.0] {
            let style = LineStyle::new(width, join, LineCap::Round, 4.0);
            let c = cover(&pieces(&zigzag, false, &style), &style, 170, 45);
            let max = c.iter().copied().fold(0.0, f32::max);
            assert!(max <= 1.0 + 1e-6, "{join:?} {width}: {max}");
            assert!(max > 0.4, "{join:?} {width}: the line is drawn");
        }
    }
}

#[test]
fn joins_and_caps_have_their_shapes() {
    // a right angle: x from 5 to 20 at y 20, then up to y 5; width 6
    let corner = [[5.0, 20.0], [20.0, 20.0], [20.0, 5.0]];
    let at = |c: &[f32], x: usize, y: usize| c[y * 30 + x];
    let make = |join, cap| {
        let style = LineStyle::new(6.0, join, cap, 4.0);
        cover(&pieces(&corner, false, &style), &style, 30, 30)
    };
    // the outer corner of the join is at (23, 23)
    let miter = make(LineJoin::Miter, LineCap::Butt);
    let bevel = make(LineJoin::Bevel, LineCap::Butt);
    let round = make(LineJoin::Round, LineCap::Butt);
    assert_eq!(at(&miter, 22, 22), 1.0, "miter: the corner is filled");
    assert_eq!(at(&bevel, 22, 22), 0.0, "bevel: the corner is cut");
    assert!(at(&round, 22, 22) == 0.0 && at(&round, 21, 21) == 1.0, "round: a quarter disc");
    // caps at (5, 20)
    let square = make(LineJoin::Miter, LineCap::Square);
    let rcap = make(LineJoin::Miter, LineCap::Round);
    assert_eq!(at(&miter, 3, 20), 0.0, "butt");
    assert_eq!(at(&square, 3, 18), 1.0, "square: a half width more");
    assert!(at(&rcap, 3, 20) == 1.0 && at(&rcap, 2, 17) == 0.0, "round cap");
    // a miter past the limit is a bevel: nothing far past the turn
    let sharp = [[5.0, 20.0], [25.0, 20.0], [5.0, 18.0]];
    let style = LineStyle::new(4.0, LineJoin::Miter, LineCap::Butt, 4.0);
    let c = cover(&pieces(&sharp, false, &style), &style, 30, 30);
    assert_eq!(at(&c, 29, 19), 0.0);
}

#[test]
fn neighbors_far_away_are_shortened_and_lines_under_a_pixel_fade() {
    let style = LineStyle::new(0.25, LineJoin::Round, LineCap::Butt, 4.0);
    assert_eq!((style.half_width, style.alpha), (0.5, 0.25));
    let p = pieces(&[[0.0, 0.0], [3000.0, 0.0], [3000.0, 10.0]], false, &style);
    assert_eq!(p[1].prev, Some([2000.0, 0.0]), "{:?}", p[1]);
    let (prev, _) = p[1].offsets();
    assert_eq!(prev, encode_offset([-1000.0, 0.0]));
}

#[test]
fn curves_are_cut_close_to_the_curve() {
    let mut poly = Polylines::default();
    assert!(poly.from_path(&[PathVerb::MoveTo(0.0, 0.0), PathVerb::QuadTo(50.0, 100.0, 100.0, 0.0)], &crate::IDENTITY));
    for p in &poly.points {
        // the curve is y = 200 t (1 - t) at x = 100 t
        let t = p[0] / 100.0;
        assert!((p[1] - 200.0 * t * (1.0 - t)).abs() < FLATNESS + 1.0 / GRID, "{p:?}");
    }
    assert!(poly.points.len() > 10);
    // a lone point that is drawn: not as lines
    assert!(!poly.from_path(&[PathVerb::MoveTo(1.0, 1.0), PathVerb::LineTo(1.0, 1.0)], &crate::IDENTITY));
}

#[test]
fn curves_and_corners_have_no_holes() {
    let curve = [PathVerb::MoveTo(4.0, 20.0), PathVerb::CubicTo(4.0, 4.0, 28.0, 4.0, 28.0, 20.0), PathVerb::QuadTo(28.0, 34.0, 16.0, 30.0), PathVerb::LineTo(8.0, 36.0), PathVerb::Close];
    // corners on the pixel grid, thin and wide
    let corner = [PathVerb::MoveTo(18.0, 10.0), PathVerb::LineTo(18.0, 61.5), PathVerb::LineTo(60.0, 61.5), PathVerb::LineTo(40.0, 30.0)];
    let cases: [(&[PathVerb], Transform, f32); 3] = [(&curve, [2.5, 0.0, 0.0, 2.5, 0.3, 0.7], 5.0), (&corner, crate::IDENTITY, 1.5), (&corner, crate::IDENTITY, 4.0)];
    for join in [LineJoin::Round, LineJoin::Miter, LineJoin::Bevel] {
        for (verbs, device, width) in &cases {
            let style = LineStyle::new(*width, join, LineCap::Round, 4.0);
            let mut poly = Polylines::default();
            assert!(poly.from_path(verbs, device));
            let mut list = Vec::new();
            poly.each_piece(&style, |p| list.push(p));
            let mut holes = Vec::new();
            for y in 0..100 {
                for x in 0..90 {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let near = list.iter().map(|q| segment_distance(p, q.a, q.b)).fold(f32::MAX, f32::min);
                    let c: f32 = list.iter().map(|q| coverage(p, q, style.half_width, style.miter_limit)).sum();
                    // (a bevel cuts the corners of the round shape: not near a point there)
                    let corner = join == LineJoin::Bevel && poly.points.iter().any(|q| ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt() < style.half_width);
                    // (half a pixel inside: the whole pixel is covered)
                    if near <= style.half_width - 0.5 && c < 0.999 && !corner {
                        holes.push((x, y, c));
                    }
                }
            }
            assert!(holes.is_empty(), "{join:?} {width}: {} holes, first {:?}", holes.len(), &holes[..holes.len().min(5)]);
        }
    }
}


#[test]
fn lines_that_cannot_overlap_are_told_apart_from_lines_that_can() {
    use PathVerb::{LineTo, MoveTo};
    let poly = |verbs: &[PathVerb]| {
        let mut p = Polylines::default();
        assert!(p.from_path(verbs, &crate::IDENTITY));
        p
    };
    // a chart line, one way in x
    assert!(poly(&[MoveTo(0.0, 5.0), LineTo(10.0, 0.0), LineTo(20.0, 8.0)]).cannot_overlap(1.5));
    // a line that turns back in x and in y can cross itself
    assert!(!poly(&[MoveTo(0.0, 0.0), LineTo(10.0, 10.0), LineTo(10.0, 0.0), LineTo(0.0, 10.0)]).cannot_overlap(1.5));
    // the rows of a grid: lines far apart
    let rows = [MoveTo(0.0, 10.0), LineTo(100.0, 10.0), MoveTo(0.0, 30.0), LineTo(100.0, 30.0), MoveTo(0.0, 50.0), LineTo(100.0, 50.0)];
    assert!(poly(&rows).cannot_overlap(1.5));
    // too close for the reach: their edges meet
    assert!(!poly(&rows).cannot_overlap(11.0));
    // rows and columns cross
    let grid = [MoveTo(0.0, 10.0), LineTo(100.0, 10.0), MoveTo(50.0, 0.0), LineTo(50.0, 100.0)];
    assert!(!poly(&grid).cannot_overlap(1.5));
}
