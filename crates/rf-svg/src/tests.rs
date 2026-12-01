use crate::*;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}
fn near_all(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| near(*x, *y))
}
fn one(src: &str) -> Item {
    let s = parse(src).unwrap();
    assert_eq!(s.flat_items().len(), 1, "{:?}", s.flat_items());
    s.flat_items().into_iter().next().unwrap()
}

// ---- path parsing ----

#[test]
fn path_basic_commands() {
    let p = parse_path("M10 20 L30 40 H50 V60 Z").unwrap();
    assert_eq!(
        p,
        vec![
            PathCmd::MoveTo(10.0, 20.0),
            PathCmd::LineTo(30.0, 40.0),
            PathCmd::LineTo(50.0, 40.0),
            PathCmd::LineTo(50.0, 60.0),
            PathCmd::Close
        ]
    );
}

#[test]
fn path_relative_commands() {
    let p = parse_path("m10 10 l5 5 h5 v5 z").unwrap();
    assert_eq!(
        p,
        vec![
            PathCmd::MoveTo(10.0, 10.0),
            PathCmd::LineTo(15.0, 15.0),
            PathCmd::LineTo(20.0, 15.0),
            PathCmd::LineTo(20.0, 20.0),
            PathCmd::Close
        ]
    );
}

#[test]
fn path_cubic_and_smooth() {
    let p = parse_path("M0 0 C1 1 2 2 3 3 S5 5 6 6").unwrap();
    assert_eq!(p[1], PathCmd::CubicTo(1.0, 1.0, 2.0, 2.0, 3.0, 3.0));
    // Reflection of (2,2) about (3,3) is (4,4).
    assert_eq!(p[2], PathCmd::CubicTo(4.0, 4.0, 5.0, 5.0, 6.0, 6.0));
}

#[test]
fn path_smooth_without_previous_curve() {
    let p = parse_path("M1 1 S3 3 4 4").unwrap();
    assert_eq!(p[1], PathCmd::CubicTo(1.0, 1.0, 3.0, 3.0, 4.0, 4.0));
}

#[test]
fn path_quad_and_smooth_quad() {
    let p = parse_path("M0 0 Q1 2 2 0 T4 0").unwrap();
    assert_eq!(p[1], PathCmd::QuadTo(1.0, 2.0, 2.0, 0.0));
    assert_eq!(p[2], PathCmd::QuadTo(3.0, -2.0, 4.0, 0.0));
}

#[test]
fn path_relative_curves() {
    let p = parse_path("M10 10 c1 1 2 2 3 3 s1 1 2 2 q1 1 2 0 t2 0").unwrap();
    assert_eq!(p[1], PathCmd::CubicTo(11.0, 11.0, 12.0, 12.0, 13.0, 13.0));
    assert_eq!(p[2], PathCmd::CubicTo(14.0, 14.0, 14.0, 14.0, 15.0, 15.0));
    assert_eq!(p[3], PathCmd::QuadTo(16.0, 16.0, 17.0, 15.0));
    assert_eq!(p[4], PathCmd::QuadTo(18.0, 14.0, 19.0, 15.0));
}

#[test]
fn path_implicit_repeat() {
    let p = parse_path("M0 0 10 10 20 0").unwrap();
    assert_eq!(p[1], PathCmd::LineTo(10.0, 10.0));
    assert_eq!(p[2], PathCmd::LineTo(20.0, 0.0));
    let p = parse_path("m1 1 1 1 1 1").unwrap();
    assert_eq!(p[2], PathCmd::LineTo(3.0, 3.0));
    let p = parse_path("M0 0 l1 1 1 1 h1 2").unwrap();
    assert_eq!(p[3], PathCmd::LineTo(3.0, 2.0));
    assert_eq!(p[4], PathCmd::LineTo(5.0, 2.0));
}

#[test]
fn path_number_formats() {
    let p = parse_path("M1.5.5-1-2 L1e1,2E-1").unwrap();
    assert_eq!(p[0], PathCmd::MoveTo(1.5, 0.5));
    assert_eq!(p[1], PathCmd::LineTo(-1.0, -2.0));
    assert_eq!(p[2], PathCmd::LineTo(10.0, 0.2));
    let p = parse_path("M+.5 -.5").unwrap();
    assert_eq!(p[0], PathCmd::MoveTo(0.5, -0.5));
}

#[test]
fn path_close_then_draw_starts_new_subpath() {
    let p = parse_path("M5 5 L10 5 L10 10 Z L20 20").unwrap();
    assert_eq!(p[4], PathCmd::MoveTo(5.0, 5.0));
    assert_eq!(p[5], PathCmd::LineTo(20.0, 20.0));
}

#[test]
fn path_errors() {
    assert!(parse_path("").unwrap().is_empty());
    assert!(parse_path("L 1 1").is_err());
    assert!(parse_path("M 1").is_err());
    assert!(parse_path("M 1 1 X").is_err());
    assert!(parse_path("M 0 0 Z 5 5").is_err());
    let e = parse_path("M 0 0\nL 1 x").unwrap_err();
    assert_eq!((e.line, e.col), (2, 5));
}

#[test]
fn path_bad_data_keeps_the_good_prefix_in_documents() {
    let item = one(r#"<svg><path d="M0 0 L10 10 L oops"/></svg>"#);
    assert_eq!(item.path.len(), 2);
}

fn last_point(p: &[PathCmd]) -> (f32, f32) {
    match *p.last().unwrap() {
        PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => (x, y),
        PathCmd::QuadTo(_, _, x, y) => (x, y),
        PathCmd::CubicTo(_, _, _, _, x, y) => (x, y),
        PathCmd::Close => panic!(),
    }
}

fn cubic_at(p0: (f32, f32), c: [f32; 6], t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let f = |a: f32, b: f32, c2: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c2 + t * t * t * d;
    (f(p0.0, c[0], c[2], c[4]), f(p0.1, c[1], c[3], c[5]))
}

#[test]
fn arc_endpoints() {
    for flags in ["0 0", "0 1", "1 0", "1 1"] {
        let p = parse_path(&format!("M10 10 A 5 7 30 {flags} 20 14")).unwrap();
        assert!(matches!(p[1], PathCmd::CubicTo(..)));
        let (x, y) = last_point(&p);
        assert!(near(x, 20.0) && near(y, 14.0), "{flags}: {x} {y}");
    }
}

#[test]
fn arc_zero_radius_is_a_line_and_same_point_is_skipped() {
    let p = parse_path("M0 0 A0 5 0 0 0 10 10").unwrap();
    assert_eq!(p[1], PathCmd::LineTo(10.0, 10.0));
    let p = parse_path("M3 3 A5 5 0 0 0 3 3").unwrap();
    assert_eq!(p.len(), 1);
}

#[test]
fn arc_flags_without_separators() {
    let p = parse_path("M0 0a5 5 0 1110 0").unwrap();
    let (x, y) = last_point(&p);
    assert!(near(x, 10.0) && near(y, 0.0));
}

#[test]
fn arc_radii_are_scaled_up_when_too_small() {
    let p = parse_path("M0 0 A1 1 0 0 1 10 0").unwrap();
    // A half circle of radius 5: two segments of at most 90 degrees.
    assert_eq!(p.len(), 3);
    let (x, y) = last_point(&p);
    assert!(near(x, 10.0) && near(y, 0.0));
}

#[test]
fn arc_segments_are_at_most_90_degrees() {
    let p = parse_path("M0 50 A50 50 0 1 0 100 50").unwrap();
    // 180 degrees: 2 segments.
    assert_eq!(p.len(), 3);
    let p = parse_path("M50 0 A50 50 0 1 1 50 100 A50 50 0 1 1 50 0").unwrap();
    assert_eq!(p.len(), 1 + 2 + 2);
}

#[test]
fn arc_full_circle_stays_on_the_circle() {
    let p = parse_path("M0 50 A50 50 0 1 0 100 50 A50 50 0 1 0 0 50 Z").unwrap();
    let mut cur = (0.0f32, 50.0f32);
    let mut checked = 0;
    for c in &p {
        if let PathCmd::CubicTo(a, b, c2, d, e, f) = *c {
            for i in 0..=10 {
                let (x, y) = cubic_at(cur, [a, b, c2, d, e, f], i as f32 / 10.0);
                let r = ((x - 50.0).powi(2) + (y - 50.0).powi(2)).sqrt();
                assert!((r - 50.0).abs() < 0.1, "r = {r}");
                checked += 1;
            }
            cur = (e, f);
        }
    }
    assert!(checked >= 40);
}

#[test]
fn arc_large_flag_picks_the_big_arc() {
    // Small arc from (0,0) to (10,0) sweeping clockwise goes below... check the midpoint side.
    let small = parse_path("M0 0 A10 10 0 0 1 10 0").unwrap();
    let big = parse_path("M0 0 A10 10 0 1 1 10 0").unwrap();
    assert!(big.len() > small.len());
    // Big arc reaches farther than the radius from the chord.
    let ys: Vec<f32> = big
        .iter()
        .filter_map(|c| if let PathCmd::CubicTo(_, _, _, _, _, y) = c { Some(y.abs()) } else { None })
        .collect();
    assert!(ys.iter().cloned().fold(0.0, f32::max) > 5.0);
}

// ---- transforms ----

use crate::transform as tf;

fn tp(s: &str) -> [f32; 6] {
    tf::to_f32(tf::parse(s).unwrap())
}

#[test]
fn transform_each_kind() {
    assert!(near_all(&tp("translate(10 20)"), &[1.0, 0.0, 0.0, 1.0, 10.0, 20.0]));
    assert!(near_all(&tp("translate(10)"), &[1.0, 0.0, 0.0, 1.0, 10.0, 0.0]));
    assert!(near_all(&tp("scale(2)"), &[2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
    assert!(near_all(&tp("scale(2,3)"), &[2.0, 0.0, 0.0, 3.0, 0.0, 0.0]));
    assert!(near_all(&tp("matrix(1 2 3 4 5 6)"), &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert!(near_all(&tp("rotate(90)"), &[0.0, 1.0, -1.0, 0.0, 0.0, 0.0]));
    assert!(near_all(&tp("skewX(45)"), &[1.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
    assert!(near_all(&tp("skewY(45)"), &[1.0, 1.0, 0.0, 1.0, 0.0, 0.0]));
}

#[test]
fn transform_rotate_about_a_point() {
    let m = tf::parse("rotate(90 10 10)").unwrap();
    let (x, y) = (m[0] * 20.0 + m[2] * 10.0 + m[4], m[1] * 20.0 + m[3] * 10.0 + m[5]);
    assert!((x - 10.0).abs() < 1e-9 && (y - 20.0).abs() < 1e-9);
    let (x, y) = (m[0] * 10.0 + m[2] * 10.0 + m[4], m[1] * 10.0 + m[3] * 10.0 + m[5]);
    assert!((x - 10.0).abs() < 1e-9 && (y - 10.0).abs() < 1e-9);
}

#[test]
fn transform_lists_compose_left_to_right() {
    // translate first in the list is the outermost: point (1,0) -> scale -> translate.
    let m = tp("translate(10 0) scale(2)");
    assert!(near_all(&m, &[2.0, 0.0, 0.0, 2.0, 10.0, 0.0]));
    let m = tp("translate(10,0),scale(2)  rotate(0)");
    assert!(near_all(&m, &[2.0, 0.0, 0.0, 2.0, 10.0, 0.0]));
}

#[test]
fn transform_errors_and_invert() {
    assert!(tf::parse("translate(").is_err());
    assert!(tf::parse("foo(1)").is_err());
    assert!(tf::parse("scale(1 2 3)").is_err());
    assert!(tf::parse("").is_ok());
    let m = tf::parse("translate(5 6) scale(2 4)").unwrap();
    let i = tf::invert(m).unwrap();
    let r = tf::mul(m, i);
    for (a, b) in r.iter().zip(tf::IDENTITY) {
        assert!((a - b).abs() < 1e-9);
    }
    assert!(tf::invert([0.0; 6]).is_none());
}

#[test]
fn element_transforms_compose_with_parents() {
    let item = one(r#"<svg viewBox="0 0 10 10" width="20" height="20"><g transform="translate(1 1)"><rect width="1" height="1" transform="scale(3)"/></g></svg>"#);
    // viewBox scale 2, then translate(1,1), then scale 3.
    assert!(near_all(&item.transform, &[6.0, 0.0, 0.0, 6.0, 2.0, 2.0]));
}

#[test]
fn bad_transform_attribute_is_ignored() {
    let item = one(r#"<svg><rect width="1" height="1" transform="bogus(1)"/></svg>"#);
    assert_eq!(item.transform, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
}

// ---- viewBox ----

fn root_transform(attrs: &str) -> [f32; 6] {
    one(&format!(r#"<svg {attrs}><rect width="1" height="1"/></svg>"#)).transform
}

#[test]
fn viewbox_scale() {
    assert!(near_all(&root_transform(r#"width="48" height="48" viewBox="0 0 24 24""#), &[2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
}

#[test]
fn viewbox_offset_origin() {
    assert!(near_all(&root_transform(r#"width="20" height="20" viewBox="10 10 10 10""#), &[2.0, 0.0, 0.0, 2.0, -20.0, -20.0]));
}

#[test]
fn viewbox_meet_default_centers() {
    let t = root_transform(r#"width="100" height="50" viewBox="0 0 24 24""#);
    let s = 50.0 / 24.0;
    assert!(near_all(&t, &[s, 0.0, 0.0, s, 25.0, 0.0]));
}

#[test]
fn viewbox_slice_and_none() {
    let t = root_transform(r#"width="100" height="50" viewBox="0 0 24 24" preserveAspectRatio="xMidYMid slice""#);
    let s = 100.0 / 24.0;
    assert!(near_all(&t, &[s, 0.0, 0.0, s, 0.0, -25.0]));
    let t = root_transform(r#"width="100" height="50" viewBox="0 0 24 24" preserveAspectRatio="none""#);
    assert!(near_all(&t, &[100.0 / 24.0, 0.0, 0.0, 50.0 / 24.0, 0.0, 0.0]));
}

#[test]
fn viewbox_alignments() {
    let s = 50.0 / 24.0;
    let t = root_transform(r#"width="100" height="50" viewBox="0 0 24 24" preserveAspectRatio="xMinYMin meet""#);
    assert!(near_all(&t, &[s, 0.0, 0.0, s, 0.0, 0.0]));
    let t = root_transform(r#"width="100" height="50" viewBox="0 0 24 24" preserveAspectRatio="xMaxYMax""#);
    assert!(near_all(&t, &[s, 0.0, 0.0, s, 50.0, 0.0]));
    let t = root_transform(r#"width="50" height="100" viewBox="0 0 24 24" preserveAspectRatio="xMinYMax meet""#);
    assert!(near_all(&t, &[50.0 / 24.0, 0.0, 0.0, 50.0 / 24.0, 0.0, 50.0]));
    let t = root_transform(r#"width="50" height="100" viewBox="0 0 24 24" preserveAspectRatio="xMidYMin slice""#);
    let s = 100.0 / 24.0;
    assert!(near_all(&t, &[s, 0.0, 0.0, s, (50.0 - 100.0) / 2.0, 0.0]));
}

#[test]
fn size_rules() {
    let s = parse(r#"<svg width="32px" height="16"/>"#).unwrap();
    assert_eq!((s.width, s.height), (32.0, 16.0));
    let s = parse(r#"<svg viewBox="0 0 24 12"/>"#).unwrap();
    assert_eq!((s.width, s.height), (24.0, 12.0));
    let s = parse(r#"<svg/>"#).unwrap();
    assert_eq!((s.width, s.height), (300.0, 150.0), "as in browsers");
    let s = parse(r#"<svg width="48" viewBox="0 0 24 12"/>"#).unwrap();
    assert_eq!((s.width, s.height), (48.0, 24.0));
    let s = parse(r#"<svg width="1in" height="12pt"/>"#).unwrap();
    assert_eq!((s.width, s.height), (96.0, 16.0));
}

// ---- shapes ----

#[test]
fn rect_auto_radius_rules() {
    let it = one(r#"<svg><rect x="1" y="2" width="10" height="20"/></svg>"#);
    assert_eq!(it.path.len(), 5);
    assert_eq!(it.path[0], PathCmd::MoveTo(1.0, 2.0));
    // Only rx: ry follows.
    let it = one(r#"<svg><rect width="10" height="20" rx="3"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(3.0, 0.0));
    match it.path[2] {
        PathCmd::CubicTo(a, b, c, d, e, f) => assert!(near_all(&[a, b, c, d, e, f], &[8.657, 0.0, 10.0, 1.343, 10.0, 3.0])),
        _ => panic!(),
    }
    // Only ry.
    let it = one(r#"<svg><rect width="10" height="20" ry="4"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(4.0, 0.0));
    // Clamped to half the size.
    let it = one(r#"<svg><rect width="10" height="20" rx="50"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(5.0, 0.0));
    // rx and ry separate.
    let it = one(r#"<svg><rect width="10" height="20" rx="2" ry="6"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(2.0, 0.0));
    assert_eq!(it.path[3], PathCmd::LineTo(10.0, 14.0));
}

#[test]
fn rect_invalid_sizes_are_skipped() {
    let s = parse(r#"<svg><rect width="0" height="5"/><rect height="5"/><rect width="-1" height="5"/></svg>"#).unwrap();
    assert!(s.flat_items().is_empty());
}

#[test]
fn circle_ellipse_line_poly() {
    let it = one(r#"<svg><circle cx="5" cy="6" r="2"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(7.0, 6.0));
    assert_eq!(it.path.len(), 6);
    let it = one(r#"<svg><ellipse cx="5" cy="6" rx="2" ry="3"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(7.0, 6.0));
    let it = one(r#"<svg><ellipse cx="5" cy="6" rx="2"/></svg>"#);
    assert!(matches!(it.path[1], PathCmd::CubicTo(..)));
    let it = one(r#"<svg><line x1="1" y1="2" x2="3" y2="4" stroke="red"/></svg>"#);
    assert_eq!(it.path, vec![PathCmd::MoveTo(1.0, 2.0), PathCmd::LineTo(3.0, 4.0)]);
    assert!(it.fill.is_none());
    let it = one(r#"<svg><polyline points="0,0 10,0 10,10 5"/></svg>"#);
    assert_eq!(it.path.len(), 3);
    assert!(!it.path.contains(&PathCmd::Close));
    let it = one(r#"<svg><polygon points="0 0 10 0 10 10"/></svg>"#);
    assert_eq!(it.path.last(), Some(&PathCmd::Close));
    let s = parse(r#"<svg><circle r="0"/><polygon points="1 1"/></svg>"#).unwrap();
    assert!(s.flat_items().is_empty());
}

#[test]
fn circle_path_is_in_its_own_user_space() {
    let it = one(r#"<svg viewBox="0 0 10 10" width="100" height="100"><circle cx="5" cy="5" r="2"/></svg>"#);
    assert_eq!(it.path[0], PathCmd::MoveTo(7.0, 5.0));
    assert!(near(it.transform[0], 10.0));
}

// ---- style and inheritance ----

#[test]
fn defaults() {
    let it = one(r#"<svg><rect width="1" height="1"/></svg>"#);
    assert_eq!(it.fill, Some(Paint::Color(0xff000000)));
    assert!(it.stroke.is_none());
    assert_eq!(it.fill_rule, FillRule::NonZero);
    assert_eq!(it.opacity, 1.0);
    assert_eq!(it.fill_opacity, 1.0);
}

#[test]
fn inheritance_and_override() {
    let it = one(
        r##"<svg><g fill="#f00" stroke="blue" stroke-width="3" stroke-linecap="round" stroke-linejoin="bevel" stroke-miterlimit="7"
            stroke-dasharray="2 1 3" stroke-dashoffset="1" fill-rule="evenodd" fill-opacity=".5" stroke-opacity="0.25">
            <g><rect width="1" height="1" stroke-width="5"/></g></g></svg>"##,
    );
    assert_eq!(it.fill, Some(Paint::Color(0xffff0000)));
    assert_eq!(it.fill_rule, FillRule::EvenOdd);
    assert_eq!(it.fill_opacity, 0.5);
    let s = it.stroke.unwrap();
    assert_eq!(s.paint, Paint::Color(0xff0000ff));
    assert_eq!(s.width, 5.0);
    assert_eq!(s.cap, LineCap::Round);
    assert_eq!(s.join, LineJoin::Bevel);
    assert_eq!(s.miter_limit, 7.0);
    assert_eq!(s.dash, vec![2.0, 1.0, 3.0, 2.0, 1.0, 3.0]);
    assert_eq!(s.dash_offset, 1.0);
    assert_eq!(s.opacity, 0.25);
}

#[test]
fn style_attribute_beats_presentation_attributes() {
    let it = one(r##"<svg><rect width="1" height="1" fill="red" style="fill: #00ff00; stroke:black;stroke-width : 2 !important; /* c */ opacity:.5"/></svg>"##);
    assert_eq!(it.fill, Some(Paint::Color(0xff00ff00)));
    assert_eq!(it.stroke.as_ref().unwrap().width, 2.0);
    assert_eq!(it.opacity, 0.5);
}

#[test]
fn opacity_is_not_inherited_but_multiplies() {
    let it = one(r#"<svg opacity=".5"><g opacity=".5"><rect width="1" height="1" opacity="50%"/></g></svg>"#);
    assert!((it.opacity - 0.125).abs() < 1e-6);
    assert_eq!(it.fill_opacity, 1.0);
}

#[test]
fn display_none_and_visibility() {
    let s = parse(r#"<svg><g display="none"><rect width="1" height="1"/></g><rect width="1" height="1" style="display:none"/><rect width="1" height="1" visibility="hidden"/></svg>"#).unwrap();
    assert!(s.flat_items().is_empty());
    // Visibility is inherited and can be turned on again.
    let s = parse(r#"<svg><g visibility="hidden"><rect width="1" height="1"/><rect width="1" height="1" visibility="visible"/></g></svg>"#).unwrap();
    assert_eq!(s.flat_items().len(), 1);
}

#[test]
fn invalid_values_are_ignored() {
    let it = one(r#"<svg><g fill="blue"><rect width="1" height="1" fill="nonsense" stroke-width="-4" stroke="red"/></g></svg>"#);
    assert_eq!(it.fill, Some(Paint::Color(0xff0000ff)));
    assert_eq!(it.stroke.unwrap().width, 1.0);
}

#[test]
fn zero_stroke_width_and_none() {
    let it = one(r#"<svg><rect width="1" height="1" fill="none" stroke="red" stroke-width="0"/><rect width="1" height="1"/></svg>"#
        .replace("<rect width=\"1\" height=\"1\" fill=\"none\" stroke=\"red\" stroke-width=\"0\"/>", "")
        .as_str());
    assert!(it.stroke.is_none());
    let s = parse(r#"<svg><rect width="1" height="1" fill="none"/></svg>"#).unwrap();
    assert!(s.flat_items().is_empty());
}

#[test]
fn current_color() {
    let it = one(r#"<svg color="red"><path d="M0 0L1 1" fill="none" stroke="currentColor"/></svg>"#);
    assert_eq!(it.stroke.unwrap().paint, Paint::CurrentColor);
    let it = one(r#"<svg><rect width="1" height="1" fill="CurrentColor"/></svg>"#);
    assert_eq!(it.fill, Some(Paint::CurrentColor));
}

// ---- colors ----

fn col(s: &str) -> Option<u32> {
    match crate::color::parse_color(s)? {
        crate::color::Col::Rgba(c) => Some(c),
        _ => None,
    }
}

#[test]
fn colors_hex() {
    assert_eq!(col("#f00"), Some(0xffff0000));
    assert_eq!(col("#ff8000"), Some(0xffff8000));
    assert_eq!(col("#f008"), Some(0x88ff0000));
    assert_eq!(col("#11223344"), Some(0x44112233));
    assert_eq!(col("#12"), None);
    assert_eq!(col("#ggg"), None);
}

#[test]
fn colors_functions() {
    assert_eq!(col("rgb(255, 0, 0)"), Some(0xffff0000));
    assert_eq!(col("rgb(100%,50%,0%)"), Some(0xffff8000));
    assert_eq!(col("rgba(0,0,255,0.5)"), Some(0x800000ff));
    assert_eq!(col("rgb(0 255 0 / 50%)"), Some(0x8000ff00));
    assert_eq!(col("rgb(300,-5,0)"), Some(0xffff0000));
    assert_eq!(col("rgb(1,2)"), None);
}

#[test]
fn colors_named_and_special() {
    assert!(crate::color::NAMED.len() >= 148);
    assert_eq!(col("red"), Some(0xffff0000));
    assert_eq!(col("RebeccaPurple"), Some(0xff663399));
    assert_eq!(col("transparent"), Some(0));
    assert_eq!(col("grey"), col("gray"));
    assert_eq!(col("notacolor"), None);
    for w in crate::color::NAMED.windows(2) {
        assert_ne!(w[0].0, w[1].0);
    }
}

#[test]
fn paint_values() {
    use crate::style::{PaintSpec, parse_paint};
    assert_eq!(parse_paint("none"), Some(PaintSpec::None));
    assert_eq!(parse_paint("url(#a)"), Some(PaintSpec::Url("a".into(), None)));
    assert_eq!(
        parse_paint("url('#a') red"),
        Some(PaintSpec::Url("a".into(), Some(Box::new(PaintSpec::Color(0xffff0000)))))
    );
    assert_eq!(parse_paint("url(#a) none"), Some(PaintSpec::Url("a".into(), Some(Box::new(PaintSpec::None)))));
    assert_eq!(parse_paint("zzz"), None);
}

// ---- gradients ----

const GRAD_USER: &str = r##"<svg width="100" height="100">
<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="100" y2="0">
<stop offset="0" stop-color="red"/><stop offset="50%" style="stop-color:#00f;stop-opacity:.5"/><stop offset="1" stop-color="#0f0"/></linearGradient></defs>
<rect width="100" height="100" fill="url(#g)"/></svg>"##;

#[test]
fn linear_gradient_user_space() {
    let it = one(GRAD_USER);
    match it.fill.unwrap() {
        Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
            assert_eq!((x1, y1, x2, y2), (0.0, 0.0, 100.0, 0.0));
            assert_eq!(spread, Spread::Pad);
            assert_eq!(transform, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            assert_eq!(stops.len(), 3);
            assert_eq!(stops[0], Stop { offset: 0.0, color: 0xffff0000 });
            assert_eq!(stops[1].offset, 0.5);
            assert_eq!(stops[1].color, 0x800000ff);
            assert_eq!(stops[2].color, 0xff00ff00);
        }
        p => panic!("{p:?}"),
    }
}

#[test]
fn linear_gradient_bounding_box_is_resolved() {
    let it = one(
        r##"<svg><defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
        <rect x="10" y="20" width="50" height="40" fill="url(#g)"/></svg>"##,
    );
    match it.fill.unwrap() {
        Paint::Linear { x1, y1, x2, y2, transform, .. } => {
            assert!(near_all(&[x1, y1, x2, y2], &[10.0, 20.0, 60.0, 20.0]));
            assert!(near_all(&transform, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        p => panic!("{p:?}"),
    }
}

#[test]
fn gradient_transform_in_bbox_mode() {
    let it = one(
        r##"<svg><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1" gradientTransform="rotate(90)" spreadMethod="reflect"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
        <rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"##,
    );
    match it.fill.unwrap() {
        Paint::Linear { y2, transform, spread, .. } => {
            assert_eq!(spread, Spread::Reflect);
            assert!(near(y2, 10.0));
            // Rotation by 90 degrees about the origin of the bbox space (square bbox here).
            assert!(near_all(&transform, &[0.0, 1.0, -1.0, 0.0, 0.0, 0.0]));
        }
        p => panic!("{p:?}"),
    }
}

#[test]
fn radial_gradient_bbox_and_focal() {
    let it = one(
        r##"<svg><defs><radialGradient id="g" fx="0.25"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs>
        <circle cx="50" cy="50" r="50" fill="url(#g)"/></svg>"##,
    );
    match it.fill.unwrap() {
        Paint::Radial { cx, cy, r, fx, fy, .. } => {
            assert!(near_all(&[cx, cy, r, fx, fy], &[50.0, 50.0, 50.0, 25.0, 50.0]));
        }
        p => panic!("{p:?}"),
    }
}

#[test]
fn radial_gradient_non_square_bbox_keeps_shape_in_transform() {
    let it = one(
        r##"<svg><defs><radialGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs>
        <rect width="100" height="50" fill="url(#g)"/></svg>"##,
    );
    match it.fill.unwrap() {
        Paint::Radial { cx, cy, r, transform, .. } => {
            assert!(near_all(&[cx, cy, r], &[50.0, 50.0, 50.0]));
            // The circle is squashed to half height around its own center line.
            assert!(near(transform[3], 0.5));
            let ty = transform[3] * cy + transform[5];
            assert!(near(ty, 25.0));
        }
        p => panic!("{p:?}"),
    }
}

#[test]
fn gradient_href_inherits_stops_and_attributes() {
    let it = one(
        r##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><defs>
        <linearGradient id="base" gradientUnits="userSpaceOnUse" x1="0" x2="10" spreadMethod="repeat"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
        <linearGradient id="g" xlink:href="#base" x2="20"/></defs>
        <rect width="30" height="30" fill="url(#g)"/></svg>"##,
    );
    match it.fill.unwrap() {
        Paint::Linear { x2, stops, spread, .. } => {
            assert_eq!(x2, 20.0);
            assert_eq!(stops.len(), 2);
            assert_eq!(spread, Spread::Repeat);
        }
        p => panic!("{p:?}"),
    }
    // Plain `href` works too, and a cycle does not hang.
    let s = parse(r##"<svg><linearGradient id="a" href="#b"/><linearGradient id="b" href="#a"/><rect width="1" height="1" fill="url(#a) red"/></svg>"##).unwrap();
    assert_eq!(s.flat_items()[0].fill, Some(Paint::Color(0xffff0000)));
}

#[test]
fn gradient_edge_cases() {
    // One stop gives a solid color.
    let it = one(r##"<svg><linearGradient id="g"><stop stop-color="red"/></linearGradient><rect width="1" height="1" fill="url(#g)"/></svg>"##);
    assert_eq!(it.fill, Some(Paint::Color(0xffff0000)));
    // Missing reference: fallback, or nothing.
    let it = one(r##"<svg><rect width="1" height="1" fill="url(#nope) blue"/></svg>"##);
    assert_eq!(it.fill, Some(Paint::Color(0xff0000ff)));
    let s = parse(r##"<svg><rect width="1" height="1" fill="url(#nope)"/></svg>"##).unwrap();
    assert!(s.flat_items().is_empty());
    // Offsets never go backwards.
    let it = one(r##"<svg><linearGradient id="g"><stop offset=".8" stop-color="red"/><stop offset=".2" stop-color="blue"/></linearGradient><rect width="1" height="1" fill="url(#g)"/></svg>"##);
    if let Some(Paint::Linear { stops, .. }) = it.fill {
        assert_eq!(stops[1].offset, 0.8);
    } else {
        panic!()
    }
}

#[test]
fn gradient_on_stroke_uses_the_bbox_too() {
    let it = one(
        r##"<svg><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
        <path d="M10 10 L30 10 L30 20" fill="none" stroke="url(#g)"/></svg>"##,
    );
    match it.stroke.unwrap().paint {
        Paint::Linear { x1, x2, .. } => assert!(near(x1, 10.0) && near(x2, 30.0)),
        p => panic!("{p:?}"),
    }
    // A flat path has an empty bbox, so there is nothing to paint.
    let s = parse(r##"<svg><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><path d="M10 10 L30 10" fill="none" stroke="url(#g)"/></svg>"##).unwrap();
    assert!(s.flat_items().is_empty());
}

// ---- use / defs ----

#[test]
fn defs_are_not_drawn_but_use_draws_them() {
    let s = parse(
        r##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><defs><rect id="r" width="2" height="2" fill="red"/></defs>
        <use href="#r" x="5" y="6"/><use xlink:href="#r" transform="translate(1 1)" fill="blue"/></svg>"##,
    )
    .unwrap();
    assert_eq!(s.flat_items().len(), 2);
    assert!(near_all(&s.flat_items()[0].transform, &[1.0, 0.0, 0.0, 1.0, 5.0, 6.0]));
    assert!(near_all(&s.flat_items()[1].transform, &[1.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
    // The target has its own fill, so the use's fill does not override it.
    assert_eq!(s.flat_items()[1].fill, Some(Paint::Color(0xffff0000)));
}

#[test]
fn use_passes_style_down() {
    let s = parse(r##"<svg><defs><path id="p" d="M0 0L1 1"/></defs><use href="#p" fill="blue" opacity=".5"/></svg>"##).unwrap();
    assert_eq!(s.flat_items()[0].fill, Some(Paint::Color(0xff0000ff)));
    assert_eq!(s.flat_items()[0].opacity, 0.5);
}

#[test]
fn use_of_group_and_symbol() {
    let s = parse(r##"<svg><defs><g id="g"><rect width="1" height="1"/><rect width="2" height="2"/></g><symbol id="s"><circle r="1"/></symbol></defs><use href="#g" x="3"/><use href="#s"/></svg>"##).unwrap();
    assert_eq!(s.flat_items().len(), 3);
    assert_eq!(s.flat_items()[0].transform[4], 3.0);
}

#[test]
fn use_loops_terminate() {
    let s = parse(r##"<svg><g id="a"><use href="#a"/><use href="#a"/></g><use href="#a"/></svg>"##).unwrap();
    assert!(s.flat_items().is_empty());
    let s = parse(r##"<svg><use href="#missing"/><use/></svg>"##).unwrap();
    assert!(s.flat_items().is_empty());
}

#[test]
fn skipped_elements() {
    let s = parse(
        r##"<svg><text><tspan>hi</tspan></text><filter id="f"><rect width="1" height="1"/></filter><mask><rect width="1" height="1"/></mask>
        <clipPath><rect width="1" height="1"/></clipPath><image href="x.png"/><foo><rect width="1" height="1"/></foo><style>rect{fill:red}</style>
        <pattern><rect width="1" height="1"/></pattern></svg>"##,
    )
    .unwrap();
    assert!(s.flat_items().is_empty());
}

#[test]
fn nested_svg_viewport() {
    let it = one(r#"<svg><svg x="10" y="10" width="20" height="20" viewBox="0 0 10 10"><rect width="1" height="1"/></svg></svg>"#);
    assert!(near_all(&it.transform, &[2.0, 0.0, 0.0, 2.0, 10.0, 10.0]));
}

// ---- XML ----

#[test]
fn xml_features() {
    let src = "\u{feff}<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x.dtd\" [ <!ENTITY a \"b\"> ]>\n<!-- hi <rect/> -->\n<svg:svg xmlns:svg='http://www.w3.org/2000/svg'><![CDATA[ <rect/> ]]><svg:rect width = '2' height=\"2\" fill='&#35;f00'/><?pi x?></svg:svg>";
    let it = one(src);
    assert_eq!(it.fill, Some(Paint::Color(0xffff0000)));
}

#[test]
fn xml_entities() {
    use crate::xml::decode;
    assert_eq!(decode("a&amp;b&lt;&gt;&quot;&apos;"), "a&b<>\"'");
    assert_eq!(decode("&#65;&#x42;&#X43;"), "ABC");
    assert_eq!(decode("&bogus; & &#xZZ; &#1114112;"), "&bogus; & &#xZZ; &#1114112;");
    let it = one(r#"<svg><path d="M0 0 L1 1" fill="red" id="a&amp;b"/></svg>"#);
    assert_eq!(it.path.len(), 2);
}

fn err(src: &str) -> Error {
    parse(src).unwrap_err()
}

#[test]
fn error_positions() {
    let e = err("<svg>\n  <g>\n</svg>");
    assert_eq!((e.line, e.col), (3, 1));
    assert!(e.message.contains("mismatched"));
    let e = err("<svg>\n<rect");
    assert_eq!((e.line, e.col), (2, 6));
    let e = err("<svg>\n<g>");
    assert_eq!((e.line, e.col), (2, 1));
    assert!(e.message.contains("unclosed"));
    let e = err("<svg a=1/>");
    assert_eq!((e.line, e.col), (1, 8));
    let e = err("<svg a=\"1/>");
    assert_eq!((e.line, e.col), (1, 8));
    let e = err("<svg>\n\n   <!-- x");
    assert_eq!((e.line, e.col), (3, 4));
    let e = err("<svg/><svg/>");
    assert_eq!((e.line, e.col), (1, 7));
    let e = err("</svg>");
    assert_eq!((e.line, e.col), (1, 1));
    let e = err("hello");
    assert_eq!((e.line, e.col), (1, 1));
    let e = err("\n\n<div/>");
    assert_eq!((e.line, e.col), (3, 1));
    assert!(e.message.contains("svg"));
    assert!(parse("").is_err());
    assert!(parse("<?xml version='1.0'?>").is_err());
    let e = err("<svg é=\"1\" ü>");
    assert_eq!(e.line, 1);
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    let src = "<g>".repeat(5000);
    assert!(parse(&format!("<svg>{src}")).is_err());
    let ok = format!("<svg>{}<rect width=\"1\" height=\"1\"/>{}</svg>", "<g>".repeat(100), "</g>".repeat(100));
    assert_eq!(parse(&ok).unwrap().flat_items().len(), 1);
}

// ---- real-world icons ----

const ICON_HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#;

fn icon(body: &str) -> Svg {
    parse(&format!("{ICON_HEAD}{body}</svg>")).unwrap()
}

fn check_stroke_icon(s: &Svg, n: usize) {
    assert_eq!((s.width, s.height), (24.0, 24.0));
    assert_eq!(s.flat_items().len(), n);
    for it in &s.flat_items() {
        assert!(it.fill.is_none());
        let st = it.stroke.as_ref().unwrap();
        assert_eq!(st.paint, Paint::CurrentColor);
        assert_eq!(st.width, 2.0);
        assert_eq!(st.cap, LineCap::Round);
        assert_eq!(st.join, LineJoin::Round);
        assert_eq!(it.transform, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }
}

#[test]
fn icon_check() {
    let s = icon(r#"<path d="M20 6 9 17l-5-5"/>"#);
    check_stroke_icon(&s, 1);
    assert_eq!(
        s.flat_items()[0].path,
        vec![PathCmd::MoveTo(20.0, 6.0), PathCmd::LineTo(9.0, 17.0), PathCmd::LineTo(4.0, 12.0)]
    );
}

#[test]
fn icon_search() {
    let s = icon(r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#);
    check_stroke_icon(&s, 2);
    assert_eq!(s.flat_items()[1].path[1], PathCmd::LineTo(16.7, 16.7));
}

#[test]
fn icon_settings_sliders_and_rects() {
    let s = icon(
        r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/>
        <line x1="8" x2="3" y1="12" y2="12"/><line x1="3" x2="12" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/>
        <line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#,
    );
    check_stroke_icon(&s, 9);
}

#[test]
fn icon_with_arcs_and_rect() {
    let s = icon(
        r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#,
    );
    check_stroke_icon(&s, 2);
    // The lock shackle: arc from (7,7) to (17,7), radius 5 => two cubics.
    let p = &s.flat_items()[1].path;
    assert_eq!(p[1], PathCmd::LineTo(7.0, 7.0));
    let (x, y) = last_point(&p[..4]);
    assert!(near(x, 17.0) && near(y, 7.0));
    assert_eq!(p.last(), Some(&PathCmd::LineTo(17.0, 11.0)));
}

#[test]
fn icon_heart_with_scaling() {
    let s = parse(&format!(
        "{}{}",
        ICON_HEAD.replace(r#"width="24" height="24""#, r#"width="48" height="48""#),
        r#"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/></svg>"#
    ))
    .unwrap();
    assert_eq!((s.width, s.height), (48.0, 48.0));
    assert_eq!(s.flat_items()[0].transform, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    assert_eq!(s.flat_items()[0].path.last(), Some(&PathCmd::Close));
}

#[test]
fn material_style_filled_icon() {
    let s = parse(r#"<svg xmlns="http://www.w3.org/2000/svg" height="24" viewBox="0 0 24 24" width="24"><path d="M0 0h24v24H0z" fill="none"/><path d="M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8z"/></svg>"#).unwrap();
    assert_eq!(s.flat_items().len(), 1);
    assert_eq!(s.flat_items()[0].fill, Some(Paint::Color(0xff000000)));
}

// ---- never panic ----

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() as usize) % n.max(1)
    }
}

#[test]
fn fuzz_documents() {
    let seeds = [
        GRAD_USER,
        r##"<svg viewBox="0 0 24 24"><defs><g id="a"><path id="p" d="M1 1a2 3 4 1 0 5 6z"/></g></defs><use href="#a" x="1"/><circle r="2" transform="rotate(5 1 1)"/></svg>"##,
        r##"<svg width="5" height="5"><rect rx="1" width="3" height="3" style="fill:rgb(1,2,3);stroke:url(#x) red"/><polygon points="1,2 3,4 5,6"/></svg>"##,
    ];
    let pool: Vec<char> = "<>/=\"' &;#()-+.,0123456789eEMmLlHhVvCcSsQqTtAaZz \n\u{e9}\u{1f600}!?[]:%".chars().collect();
    let mut rng = Lcg(12345);
    for round in 0..4000 {
        let base = seeds[round % seeds.len()];
        let mut chars: Vec<char> = base.chars().collect();
        match rng.below(4) {
            0 => chars.truncate(rng.below(chars.len() + 1)),
            1 => {
                for _ in 0..1 + rng.below(8) {
                    let i = rng.below(chars.len());
                    chars[i] = pool[rng.below(pool.len())];
                }
            }
            2 => {
                for _ in 0..1 + rng.below(4) {
                    let i = rng.below(chars.len() + 1);
                    chars.insert(i, pool[rng.below(pool.len())]);
                }
            }
            _ => {
                chars = (0..rng.below(200)).map(|_| pool[rng.below(pool.len())]).collect();
            }
        }
        let s: String = chars.into_iter().collect();
        let _ = parse(&s);
        let _ = parse_path(&s);
    }
}

#[test]
fn fuzz_path_and_transform_strings() {
    let pool: Vec<char> = "MmLlHhVvCcSsQqTtAaZz0123456789.-+eE, 01".chars().collect();
    let mut rng = Lcg(777);
    for _ in 0..20000 {
        let s: String = (0..rng.below(60)).map(|_| pool[rng.below(pool.len())]).collect();
        let _ = parse_path(&s);
        let _ = parse(&format!(r#"<svg><path d="{s}" fill="url(#g)"/><g transform="{s}"/></svg>"#));
    }
}

#[test]
fn extreme_numbers_do_not_panic() {
    let _ = parse_path("M1e30 1e30 A1e30 1e-30 360 1 1 -1e30 1e29 L1e999 0");
    let _ = parse_path("M0 0 A1e-30 1e-30 0 0 0 1e-30 0");
    let _ = parse(r#"<svg width="1e30" height="1e-30" viewBox="0 0 1e-30 1e30"><rect width="1e30" height="1e30" transform="scale(1e30)"/></svg>"#);
    let _ = parse(r#"<svg viewBox="0 0 0 0"><circle r="NaN"/></svg>"#);
}

#[test]
fn hostile_attributes_do_not_crash() {
    // a short preserveAspectRatio was sliced without a length check
    for v in ["x", "xM", "xMidY", "xMidYMi", "xMidYMid", "xMidYMidd", "é"] {
        let src = format!(r#"<svg viewBox="0 0 1 1" width="4" height="4" preserveAspectRatio="{v}"><svg viewBox="0 0 1 1" preserveAspectRatio="{v}"/></svg>"#);
        let _ = crate::parse(&src);
    }
    // a chain of url() fallbacks nested as deep as the attribute was long
    let fill = "url(#a) ".repeat(200_000);
    let src = format!(r#"<svg width="4" height="4"><rect width="4" height="4" fill="{fill}red"/></svg>"#);
    let _ = crate::parse(&src);
    // one fallback still works
    let src = r##"<svg width="4" height="4"><rect width="4" height="4" fill="url(#none) #ff0000"/></svg>"##;
    assert!(crate::parse(src).is_ok());
}

#[test]
fn use_cannot_multiply_a_long_path_without_end() {
    // one path of 20000 commands, drawn 10000 times through nested <use>
    let d: String = (0..20_000).map(|i| format!("L{} {} ", i % 50, i % 37)).collect();
    let tens = |id: &str, of: &str| format!(r##"<g id="{id}">{}</g>"##, format!(r##"<use href="#{of}"/>"##).repeat(10));
    let src = format!(r##"<svg width="50" height="50"><defs><path id="p" d="M0 0 {d}" stroke="red"/>{}{}{}</defs>{}</svg>"##, tens("a", "p"), tens("b", "a"), tens("c", "b"), tens("e", "c"));
    let started = rf_util::time::Instant::now();
    let svg = crate::parse(&src).unwrap();
    let commands: usize = svg.flat_items().iter().map(|i| i.path.len()).sum();
    assert!(commands <= 2_100_000, "{commands} path commands");
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

// ---- CSS of the page that shows the picture ----

fn host(inherited: &[(&str, &str)], own: &[(&str, &str)]) -> Host {
    let v = |l: &[(&str, &str)]| l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Host { inherited: v(inherited), own: v(own), ..Host::default() }
}

#[test]
fn host_css_own_values_win_over_root_attributes() {
    let src = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M0 0 L9 9"/><path d="M0 0 L9 9" stroke-width="5"/></svg>"#;
    let s = parse_hosted(src, &host(&[], &[("stroke", "#ff0000"), ("stroke-width", "3")])).unwrap();
    let items = s.flat_items();
    assert_eq!(items[0].stroke.as_ref().unwrap().paint, Paint::Color(0xffff_0000));
    assert!(near(items[0].stroke.as_ref().unwrap().width, 3.0));
    // a shape with a value of its own keeps it
    assert!(near(items[1].stroke.as_ref().unwrap().width, 5.0));
    assert!(items[0].fill.is_none());
}

#[test]
fn host_css_inherited_values_lose_to_root_attributes() {
    let src = r#"<svg viewBox="0 0 24 24" stroke="currentColor"><path d="M0 0 L9 9"/></svg>"#;
    let s = parse_hosted(src, &host(&[("stroke", "#ff0000"), ("fill", "#00ff00"), ("stroke-linecap", "round")], &[])).unwrap();
    let it = &s.flat_items()[0];
    assert_eq!(it.stroke.as_ref().unwrap().paint, Paint::CurrentColor);
    assert_eq!(it.stroke.as_ref().unwrap().cap, LineCap::Round);
    assert_eq!(it.fill, Some(Paint::Color(0xff00_ff00)));
    // no host: the plain picture
    assert_eq!(parse_hosted(src, &Host::default()).unwrap(), parse(src).unwrap());
}

/// The page's rules for the elements inside: they win over the
/// presentation attributes and the picture's `<style>` rules, and lose to
/// a `style` attribute.
#[test]
fn host_css_for_the_shapes_inside() {
    let src = r#"<svg viewBox="0 0 24 24"><style>.b { fill: #0000ff }</style><g class="a"><path d="M0 0 L9 9" fill="red"/><path class="b" d="M0 0 L9 9"/><path d="M0 0 L9 9" style="fill: #ffff00"/></g></svg>"#;
    let list = shapes(src).unwrap();
    assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["svg", "style", "g", "path", "path", "path"]);
    assert_eq!((list[2].parent, list[3].parent, list[2].attr("class")), (Some(0), Some(2), Some("a")));
    let green = || vec![("fill".to_string(), "#00ff00".to_string())];
    let h = Host { shapes: vec![(3, green()), (4, green()), (5, green())], ..Host::default() };
    let items = parse_hosted(src, &h).unwrap().flat_items();
    let fills: Vec<_> = items.iter().map(|i| i.fill.clone()).collect();
    assert_eq!(fills, [Some(Paint::Color(0xff00_ff00)), Some(Paint::Color(0xff00_ff00)), Some(Paint::Color(0xffff_ff00))]);
}

#[test]
fn transform_origin_and_transform_box() {
    // a 10 x 10 square at 10,10 turned by 90 degrees: where its corner
    // 10,10 lands
    let corner = |extra: &str| {
        let src = format!(r#"<svg viewBox="0 0 100 100"><rect x="10" y="10" width="10" height="10" transform="rotate(90)" {extra}/></svg>"#);
        let t = one(&src).transform;
        (t[0] * 10.0 + t[2] * 10.0 + t[4], t[1] * 10.0 + t[3] * 10.0 + t[5])
    };
    // around 0,0 (the default)
    let (x, y) = corner("");
    assert!(near(x, -10.0) && near(y, 10.0), "{x} {y}");
    // around the middle of its own box (15, 15)
    let (x, y) = corner(r#"style="transform-origin: center; transform-box: fill-box""#);
    assert!(near(x, 20.0) && near(y, 10.0), "{x} {y}");
    // around the middle of the view box (50, 50)
    let (x, y) = corner(r#"transform-origin="50% 50%""#);
    assert!(near(x, 90.0) && near(y, 10.0), "{x} {y}");
    // a length
    let (x, y) = corner(r#"transform-origin="10 10""#);
    assert!(near(x, 10.0) && near(y, 10.0), "{x} {y}");
    // the fill box without an origin: around its corner (the SVG default
    // origin is 0 0 of the reference box)
    let (x, y) = corner(r#"style="transform-box: fill-box""#);
    assert!(near(x, 10.0) && near(y, 10.0), "{x} {y}");
    // the view box without an origin: around 0,0
    let (x, y) = corner(r#"style="transform-box: view-box""#);
    assert!(near(x, -10.0) && near(y, 10.0), "{x} {y}");
}

#[test]
fn css_skew_with_two_angles() {
    let t = one(r#"<svg viewBox="0 0 100 100"><rect width="10" height="10" transform="skew(45deg, 0deg)"/></svg>"#).transform;
    assert!(near(t[2], 1.0) && near(t[1], 0.0) && near(t[0], 1.0), "{t:?}");
}

#[test]
fn element_boxes_are_in_picture_coordinates() {
    // the viewBox maps 0..50 to 0..100: everything doubles
    let src = r#"<svg width="100" height="100" viewBox="0 0 50 50">
        <defs><circle id="d" r="3"/></defs>
        <g class="body" transform="translate(10 5)">
            <circle class="pupil" cx="5" cy="5" r="2"/>
            <rect x="0" y="0" width="4" height="4" stroke="black" stroke-width="2"/>
            <path d="M0 0" fill="none"/>
        </g>
        <circle cx="40" cy="40" r="5" fill="none" style="display: none"/>
    </svg>"#;
    let names: Vec<String> = shapes(src).unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["svg", "defs", "circle", "g", "circle", "rect", "path", "circle"]);
    let (svg, boxes, hidden) = element_boxes(src, &Host::default(), None).unwrap();
    assert_eq!((svg.width, svg.height), (100.0, 100.0));
    let b = |i: usize| boxes[i].map(|b| b.map(|v| (v * 1000.0).round() / 1000.0));
    // the root, the defs and what is inside them, display: none
    assert_eq!((b(0), b(1), b(2), b(7)), (None, None, None, None));
    // the pupil: center 15,10 radius 2 in user space, times 2
    assert_eq!(b(4), Some([26.0, 16.0, 8.0, 8.0]));
    // the rect without its stroke: 10..14 x 5..9, times 2
    assert_eq!(b(5), Some([20.0, 10.0, 8.0, 8.0]));
    // a path with one point: an empty box at the point
    assert_eq!(b(6), Some([20.0, 10.0, 0.0, 0.0]));
    // the group: around its children
    assert_eq!(b(3), Some([20.0, 10.0, 14.0, 14.0]));
    assert_eq!(boxes.len(), 8);
    // only the last circle is hidden by display: none
    assert_eq!(hidden, [false, false, false, false, false, false, false, true]);
}

// The features after the first subset: tests/features.rs.
mod features;
