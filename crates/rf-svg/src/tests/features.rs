//! Groups, clips, masks, filters, style sheets, markers, patterns, images
//! and text.

use super::*;

fn nodes(src: &str) -> Vec<Node> {
    parse(src).unwrap().nodes
}

fn the_group(n: &Node) -> &Group {
    match n {
        Node::Group(g) => g,
        other => panic!("not a group: {other:?}"),
    }
}

#[test]
fn group_opacity_makes_a_group_only_when_needed() {
    // two shapes overlap: one picture
    let n = nodes(r#"<svg><g opacity=".5"><rect width="2" height="2"/><rect x="1" width="2" height="2"/></g></svg>"#);
    let g = the_group(&n[0]);
    assert_eq!(g.opacity, 0.5);
    assert_eq!(g.children.len(), 2);
    assert_eq!(g.bounds, [0.0, 0.0, 3.0, 2.0]);
    // one shape with one paint carries it itself
    let n = nodes(r#"<svg><g opacity=".5"><rect width="2" height="2"/></g></svg>"#);
    assert!(matches!(&n[0], Node::Shape(it) if it.opacity == 0.5));
    // fill and stroke overlap: a group
    let n = nodes(r#"<svg><rect width="2" height="2" stroke="red" opacity=".5"/></svg>"#);
    assert_eq!(the_group(&n[0]).opacity, 0.5);
}

#[test]
fn style_sheets_match_simple_selectors() {
    let s = parse(
        r##"<svg><style type="text/css"><![CDATA[
            .a { fill: #ff0000 } rect { fill: #00ff00; stroke: blue } g > .b { fill: #0000ff } #c { fill: #123456 }
            g .d { stroke-width: 7 } .e:hover { fill: #ffffff } .f { fill: #111111 !important }
        ]]></style>
        <circle class="a" r="1"/><rect width="1" height="1" fill="#999999"/><g><path class="b" d="M0 0h1v1z"/></g>
        <rect id="c" class="a" width="1" height="1"/><g><g><circle class="d" r="1" stroke="red"/></g></g>
        <circle class="e" r="1"/><circle class="f" r="1" style="fill: #222222"/></svg>"##,
    )
    .unwrap();
    let it = s.flat_items();
    assert_eq!(it[0].fill, Some(Paint::Color(0xffff0000)));
    // a rule beats a presentation attribute
    assert_eq!(it[1].fill, Some(Paint::Color(0xff00ff00)));
    assert_eq!(it[1].stroke.as_ref().unwrap().paint, Paint::Color(0xff0000ff));
    assert_eq!(it[2].fill, Some(Paint::Color(0xff0000ff)));
    // id beats class and type
    assert_eq!(it[3].fill, Some(Paint::Color(0xff123456)));
    assert_eq!(it[4].stroke.as_ref().unwrap().width, 7.0);
    // a pseudo-class never matches
    assert_eq!(it[5].fill, Some(Paint::Color(0xff000000)));
    // !important beats the style attribute
    assert_eq!(it[6].fill, Some(Paint::Color(0xff111111)));
}

#[test]
fn custom_properties_inside_and_from_the_host() {
    let s = parse(
        r#"<svg style="--main: #ff0000"><rect width="1" height="1" fill="var(--main)"/><rect width="1" height="1" style="fill: var(--host, #00ff00)"/>
        <rect width="1" height="1" style="fill: var(--host2)"/><g style="--w: 3"><rect width="1" height="1" stroke="red" style="stroke-width: var(--w)"/></g></svg>"#,
    )
    .unwrap();
    let it = s.flat_items();
    assert_eq!(it[0].fill, Some(Paint::Color(0xffff0000)));
    assert_eq!(it[1].fill, Some(Paint::Var { name: "--host".into(), fallback: Some(Box::new(Paint::Color(0xff00ff00))) }));
    assert_eq!(it[2].fill, Some(Paint::Var { name: "--host2".into(), fallback: None }));
    assert_eq!(it[3].stroke.as_ref().unwrap().width, 3.0);
    // a loop of variables does not hang
    let _ = parse(r#"<svg style="--a: var(--b); --b: var(--a)"><rect width="1" height="1" fill="var(--a)"/></svg>"#).unwrap();
}

#[test]
fn hsl_colors() {
    assert_eq!(col("hsl(0, 100%, 50%)"), Some(0xffff0000));
    assert_eq!(col("hsl(120deg 100% 25%)"), Some(0xff008000));
    assert_eq!(col("hsla(240, 100%, 50%, 0.5)"), Some(0x800000ff));
    assert_eq!(parse_color("currentColor"), None);
    assert_eq!(parse_color("#abc"), Some(0xffaabbcc));
}

#[test]
fn css_transform_property() {
    let it = one(r#"<svg><rect width="1" height="1" style="transform: translate(10px, 5px) rotate(90deg)"/></svg>"#);
    assert!(near_all(&it.transform, &[0.0, 1.0, -1.0, 0.0, 10.0, 5.0]));
    let it = one(r#"<svg><rect width="1" height="1" style="transform: rotate(0.25turn) translateX(2px)"/></svg>"#);
    assert!(near_all(&it.transform, &[0.0, 1.0, -1.0, 0.0, 0.0, 2.0]));
}

#[test]
fn clip_paths() {
    // a rectangle: a plain clip
    let n = nodes(r##"<svg><clipPath id="c"><rect x="1" y="2" width="3" height="4"/></clipPath><circle r="5" clip-path="url(#c)"/></svg>"##);
    let g = the_group(&n[0]);
    assert_eq!(g.mask.as_ref().unwrap().as_rect(), Some([1.0, 2.0, 3.0, 4.0]));
    // any shape, with its own clip-rule and transform
    let n = nodes(r##"<svg><clipPath id="c" transform="scale(2)"><circle r="1" clip-rule="evenodd"/><text x="0" y="0">a</text></clipPath><rect width="9" height="9" clip-path="url(#c)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert_eq!(m.as_rect(), None);
    assert_eq!(m.nodes.len(), 2);
    match &m.nodes[0] {
        Node::Shape(it) => {
            assert_eq!(it.fill_rule, FillRule::EvenOdd);
            assert_eq!(it.transform, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        }
        other => panic!("{other:?}"),
    }
    // objectBoundingBox
    let n = nodes(r##"<svg><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath><rect x="10" y="10" width="20" height="10" clip-path="url(#c)"/></svg>"##);
    assert_eq!(the_group(&n[0]).mask.as_ref().unwrap().as_rect(), Some([10.0, 10.0, 10.0, 10.0]));
    // an empty clip path hides the element; a missing one does nothing
    assert!(nodes(r##"<svg><clipPath id="c"/><rect width="1" height="1" clip-path="url(#c)"/></svg>"##).is_empty());
    assert!(matches!(nodes(r##"<svg><rect width="1" height="1" clip-path="url(#none)"/></svg>"##)[0], Node::Shape(_)));
    // a clip path on the clip path cuts too
    let n = nodes(r##"<svg><clipPath id="a"><rect width="5" height="5"/></clipPath><clipPath id="b" clip-path="url(#a)"><circle r="4"/></clipPath><rect width="9" height="9" clip-path="url(#b)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert!(matches!(&m.nodes[0], Node::Group(g) if g.mask.is_some()));
    // a clip path that names itself ends
    let _ = parse(r##"<svg><clipPath id="a" clip-path="url(#a)"><rect width="5" height="5" clip-path="url(#a)"/></clipPath><rect width="9" height="9" clip-path="url(#a)"/></svg>"##).unwrap();
}

#[test]
fn masks() {
    let n = nodes(r##"<svg><mask id="m"><rect width="10" height="10" fill="white"/></mask><rect width="10" height="10" mask="url(#m)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert!(m.luminance);
    let n = nodes(r##"<svg><mask id="m" mask-type="alpha" maskUnits="userSpaceOnUse" x="0" y="0" width="4" height="4"><circle r="9"/></mask><rect width="10" height="10" mask="url(#m)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert!(!m.luminance);
    // the circle reaches outside the mask's region: cut to it
    assert!(matches!(&m.nodes[0], Node::Group(g) if g.mask.as_ref().unwrap().as_rect() == Some([0.0, 0.0, 4.0, 4.0])));
}

#[test]
fn a_mask_with_a_hole_keeps_all_its_shapes() {
    // a white rect and a black circle over it: both stay in the mask, in
    // order (the drawer takes the luminance of them together)
    let n = nodes(
        r##"<svg viewBox="0 0 100 100"><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="50" cy="50" r="20" fill="#000"/></mask><g mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>"##,
    );
    let g = the_group(&n[0]);
    let m = g.mask.as_ref().unwrap();
    assert!(m.luminance);
    assert_eq!(m.as_rect(), None);
    let fills: Vec<_> = m.nodes.iter().map(|n| if let Node::Shape(it) = n { it.fill.clone() } else { panic!("{n:?}") }).collect();
    assert_eq!(fills, [Some(Paint::Color(0xffff_ffff)), Some(Paint::Color(0xff00_0000))]);
    assert_eq!(g.bounds, [10.0, 10.0, 80.0, 80.0]);
    // the pupil placed by transforms on a group and on the circle
    let n = nodes(
        r##"<svg viewBox="0 0 100 100"><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><g fill="#000" transform="translate(50 50) scale(20)"><circle r="1" transform="scale(1)"/></g></mask><g mask="url(#m)"><circle r="1" fill="#fff" transform="translate(50 50) scale(40)"/></g></svg>"##,
    );
    let g = the_group(&n[0]);
    assert_eq!(g.bounds, [10.0, 10.0, 80.0, 80.0]);
    let m = g.mask.as_ref().unwrap();
    assert!(matches!(&m.nodes[1], Node::Shape(it) if it.transform == [20.0, 0.0, 0.0, 20.0, 50.0, 50.0] && it.fill == Some(Paint::Color(0xff00_0000))));
    // mask-type: alpha in CSS too
    let n = nodes(r##"<svg><style>mask { mask-type: alpha }</style><mask id="m"><rect width="9" height="9"/><circle r="2"/></mask><rect width="10" height="10" mask="url(#m)"/></svg>"##);
    assert!(!the_group(&n[0]).mask.as_ref().unwrap().luminance);
    // a mask and a clip path: the clip goes around the group of the mask
    let n = nodes(
        r##"<svg viewBox="0 0 100 100"><clipPath id="a"><rect x="5" y="5" width="90" height="90"/></clipPath><mask id="m"><rect width="100" height="100" fill="#fff"/><circle cx="50" cy="50" r="20"/></mask><g clip-path="url(#a)" mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>"##,
    );
    let outer = the_group(&n[0]);
    assert_eq!(outer.mask.as_ref().unwrap().as_rect(), Some([5.0, 5.0, 90.0, 90.0]));
    let inner = the_group(&outer.children[0]);
    assert!(inner.mask.as_ref().unwrap().luminance);
    // the default region is -10% to 110% of the box (10 to 90): 2 to 98
    let region = &inner.mask.as_ref().unwrap().nodes;
    assert!(matches!(region.as_slice(), [Node::Group(g)] if g.mask.as_ref().unwrap().as_rect() == Some([2.0, 2.0, 96.0, 96.0]) && g.children.len() == 2));
}

#[test]
fn mask_units_and_content_units() {
    // objectBoundingBox (the default): the region is -10% to 110% of the box
    let n = nodes(r##"<svg><mask id="m" x="0" y="0" width="0.5" height="1"><rect width="100" height="100" fill="#fff"/></mask><rect x="10" y="10" width="20" height="10" mask="url(#m)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert!(matches!(&m.nodes[0], Node::Group(g) if g.mask.as_ref().unwrap().as_rect() == Some([10.0, 10.0, 10.0, 10.0])));
    // maskContentUnits="objectBoundingBox": the content is scaled to the box
    let n = nodes(r##"<svg><mask id="m" maskContentUnits="objectBoundingBox"><rect width=".5" height="1" fill="#fff"/></mask><rect x="10" y="10" width="20" height="10" mask="url(#m)"/></svg>"##);
    let m = the_group(&n[0]).mask.as_ref().unwrap();
    assert!(matches!(&m.nodes[0], Node::Shape(it) if it.transform == [20.0, 0.0, 0.0, 10.0, 10.0, 10.0]));
}

#[test]
fn filters_become_steps() {
    let n = nodes(r##"<svg><filter id="f"><feGaussianBlur stdDeviation="2"/></filter><rect width="10" height="10" filter="url(#f)" transform="scale(3)"/></svg>"##);
    assert_eq!(the_group(&n[0]).filter, vec![FilterOp::Blur(6.0)]);
    let n = nodes(r##"<svg><filter id="f"><feDropShadow dx="1" dy="2" stdDeviation="1"/></filter><rect width="10" height="10" filter="url(#f)"/></svg>"##);
    assert_eq!(the_group(&n[0]).filter, vec![FilterOp::DropShadow { dx: 1.0, dy: 2.0, blur: 1.0, color: 0xff000000 }]);
    // unknown or missing filters are left out
    assert!(matches!(nodes(r##"<svg><rect width="1" height="1" filter="url(#none)"/></svg>"##)[0], Node::Shape(_)));
    assert!(matches!(nodes(r##"<svg><filter id="f"><feTurbulence/></filter><rect width="1" height="1" filter="url(#f)"/></svg>"##)[0], Node::Shape(_)));
    assert!(matches!(nodes(r##"<svg><rect width="1" height="1" style="filter: sepia(1)"/></svg>"##)[0], Node::Shape(_)));
    // two shadows: a copy of the content for each
    let n = nodes(
        r##"<svg><filter id="f"><feGaussianBlur in="SourceAlpha" stdDeviation="1" result="b"/><feOffset in="b" dx="2" result="r"/><feOffset in="b" dx="-2" result="l"/>
        <feMerge><feMergeNode in="r"/><feMergeNode in="l"/><feMergeNode in="SourceGraphic"/></feMerge></filter><rect width="4" height="4" filter="url(#f)"/></svg>"##,
    );
    assert_eq!(n.len(), 3);
}

#[test]
fn blend_modes() {
    let n = nodes(r#"<svg><rect width="1" height="1" style="mix-blend-mode: multiply"/></svg>"#);
    assert_eq!(the_group(&n[0]).blend, BlendMode::Multiply);
}

#[test]
fn symbol_viewbox_and_viewport() {
    let n = nodes(r##"<svg><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol><use href="#s" x="5" y="5" width="20" height="20"/></svg>"##);
    match &n[0] {
        Node::Shape(it) => assert_eq!(it.transform, [2.0, 0.0, 0.0, 2.0, 5.0, 5.0]),
        other => panic!("{other:?}"),
    }
    // content outside the symbol's viewport is cut
    let n = nodes(r##"<svg><symbol id="s" viewBox="0 0 10 10"><circle r="20"/></symbol><use href="#s" width="10" height="10"/></svg>"##);
    assert_eq!(the_group(&n[0]).mask.as_ref().unwrap().as_rect(), Some([0.0, 0.0, 10.0, 10.0]));
}

#[test]
fn nested_svg_cuts_what_overflows() {
    let n = nodes(r#"<svg><svg width="10" height="10"><circle cx="5" cy="5" r="8"/></svg></svg>"#);
    assert!(matches!(&n[0], Node::Group(_)));
    let n = nodes(r#"<svg><svg width="10" height="10" overflow="visible"><circle cx="5" cy="5" r="8"/></svg></svg>"#);
    assert!(matches!(&n[0], Node::Shape(_)));
    let n = nodes(r#"<svg><svg width="10" height="10"><circle cx="5" cy="5" r="4"/></svg></svg>"#);
    assert!(matches!(&n[0], Node::Shape(_)));
}

#[test]
fn switch_draws_the_first_child_that_fits() {
    let it = one(r##"<svg><switch><foreignObject/><rect systemLanguage="de" width="1" height="1" fill="red"/><rect requiredExtensions="x" width="1" height="1"/><circle r="1" fill="blue"/><rect width="1" height="1"/></switch></svg>"##);
    assert_eq!(it.fill, Some(Paint::Color(0xff0000ff)));
}

#[test]
fn paint_order_and_non_scaling_stroke() {
    let it = one(r#"<svg><rect width="1" height="1" stroke="red" paint-order="stroke fill"/></svg>"#);
    assert!(it.stroke_first);
    let it = one(r#"<svg><g transform="scale(4)"><rect width="1" height="1" stroke="red" stroke-width="2" stroke-dasharray="4 4" vector-effect="non-scaling-stroke"/></g></svg>"#);
    let s = it.stroke.unwrap();
    assert_eq!(s.width, 0.5);
    assert_eq!(s.dash, vec![1.0, 1.0]);
    assert!(s.non_scaling, "the drawing takes out the scale of the picture too");
}

#[test]
fn markers_go_on_the_vertices() {
    let n = nodes(
        r##"<svg><marker id="m" markerWidth="2" markerHeight="2" orient="auto" overflow="visible"><rect width="1" height="1"/></marker>
        <path d="M0 0 L10 0 L10 10" stroke="black" stroke-width="2" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/></svg>"##,
    );
    assert_eq!(n.len(), 4);
    let t = |i: usize| match &n[i] {
        Node::Shape(it) => it.transform,
        other => panic!("{other:?}"),
    };
    // stroke-width units: scale 2; the end turns down the second segment
    assert!(near_all(&t(1), &[2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
    assert!(near_all(&t(3), &[0.0, 2.0, -2.0, 0.0, 10.0, 10.0]));
    // the marker property sets all three
    let n = nodes(r##"<svg><marker id="m" overflow="visible"><rect width="1" height="1"/></marker><polyline points="0,0 5,0 9,9" fill="none" stroke="red" style="marker: url(#m)"/></svg>"##);
    assert_eq!(n.len(), 4);
    // markers that use themselves end
    let _ = parse(r##"<svg><marker id="m"><path d="M0 0L1 1" stroke="red" marker-end="url(#m)"/></marker><path d="M0 0L1 1" stroke="red" marker-end="url(#m)"/></svg>"##).unwrap();
}

#[test]
fn patterns_are_tiles_cut_to_the_shape() {
    let n = nodes(r##"<svg><pattern id="p" width="5" height="5" patternUnits="userSpaceOnUse"><rect width="2" height="2"/></pattern><rect width="10" height="10" fill="url(#p)"/></svg>"##);
    let g = the_group(&n[0]);
    assert_eq!(g.children.len(), 4);
    assert_eq!(g.mask.as_ref().unwrap().as_rect(), Some([0.0, 0.0, 10.0, 10.0]));
    // too many tiles: no paint rather than a huge picture
    let n = nodes(r##"<svg><pattern id="p" width="0.001" height="0.001" patternUnits="userSpaceOnUse"><rect width="1" height="1"/></pattern><rect width="10" height="10" fill="url(#p)"/></svg>"##);
    assert!(n.is_empty());
    // a pattern inside its own content ends
    let _ = parse(r##"<svg><pattern id="p" width="5" height="5" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="url(#p)"/></pattern><rect width="10" height="10" fill="url(#p)"/></svg>"##).unwrap();
}

#[test]
fn images_from_data_urls() {
    let n = nodes(r#"<svg><image x="1" y="2" width="3" height="4" preserveAspectRatio="xMinYMax slice" href="data:image/png;base64,iVBO Rw=="/></svg>"#);
    match &n[0] {
        Node::Image(i) => {
            assert_eq!(&i.data[..], &[0x89, 0x50, 0x4e, 0x47]);
            assert_eq!(i.rect, [1.0, 2.0, 3.0, 4.0]);
            assert_eq!(i.align, Some((0.0, 1.0)));
            assert!(i.slice);
        }
        other => panic!("{other:?}"),
    }
    // files on disk and the network are not read
    assert!(nodes(r#"<svg><image width="3" height="4" href="photo.png"/><image href="http://x/y.png"/></svg>"#).is_empty());
    // an SVG inside joins the picture
    let n = nodes(r#"<svg><image width="20" height="20" href="data:image/svg+xml,%3Csvg viewBox='0 0 10 10'%3E%3Crect width='10' height='10'/%3E%3C/svg%3E"/></svg>"#);
    match &n[0] {
        Node::Shape(it) => assert_eq!(it.transform, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        other => panic!("{other:?}"),
    }
    // SVG images inside SVG images stop after a few levels
    let inner = "data:image/svg+xml,%3Csvg%3E%3Crect width=%271%27 height=%271%27/%3E%3C/svg%3E";
    let mid = format!("data:image/svg+xml,%3Csvg%3E%3Cimage width=%271%27 height=%271%27 href=%27{}%27/%3E%3C/svg%3E", inner.replace('%', "%25"));
    let _ = parse(&format!(r#"<svg><image width="1" height="1" href="{mid}"/></svg>"#)).unwrap();
}

#[test]
fn text_spans() {
    let n = nodes(
        r#"<svg font-family="Noto Sans" font-size="10"><text x="5" y="20" text-anchor="middle" font-weight="bold">
        Hello   <tspan fill="red" font-size="2em" font-style="italic">big</tspan>
        world</text><text x="1 2 3" y="9">abcd</text></svg>"#,
    );
    let Node::Text(t) = &n[0] else { panic!("{:?}", n[0]) };
    assert_eq!(t.anchor, Anchor::Middle);
    let texts: Vec<&str> = t.spans.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(texts, ["Hello ", "big", " world"]);
    assert_eq!(t.spans[0].x, Some(5.0));
    assert_eq!(t.spans[0].weight, 700);
    assert_eq!(t.spans[0].family, "Noto Sans");
    assert_eq!(t.spans[1].font_size, 20.0);
    assert!(t.spans[1].italic);
    assert_eq!(t.spans[1].fill, Some(Paint::Color(0xffff0000)));
    assert_eq!(t.spans[1].x, None);
    // one position per letter while the list lasts
    let Node::Text(t) = &n[1] else { panic!() };
    let texts: Vec<(&str, Option<f32>)> = t.spans.iter().map(|s| (s.text.as_str(), s.x)).collect();
    assert_eq!(texts, [("a", Some(1.0)), ("b", Some(2.0)), ("cd", Some(3.0))]);
}

#[test]
fn hostile_references_end() {
    // masks, clips, patterns, markers and filters that name each other
    let src = r##"<svg><defs>
        <mask id="m"><rect width="9" height="9" mask="url(#m)" clip-path="url(#c)" fill="url(#p)"/></mask>
        <clipPath id="c" clip-path="url(#c)"><use href="#u"/></clipPath>
        <rect id="u" width="2" height="2" clip-path="url(#c)"/>
        <pattern id="p" width="2" height="2" patternUnits="userSpaceOnUse" href="#p"><rect width="1" height="1" fill="url(#p)" mask="url(#m)"/></pattern>
        <marker id="k"><path d="M0 0L1 1" stroke="red" marker-start="url(#k)" mask="url(#m)"/></marker>
        <filter id="f" href="#f"><feGaussianBlur stdDeviation="1"/></filter>
        </defs><path d="M0 0 L5 5 L9 0" stroke="red" mask="url(#m)" clip-path="url(#c)" fill="url(#p)" marker-mid="url(#k)" filter="url(#f)"/></svg>"##;
    let started = rf_util::time::Instant::now();
    let _ = parse(src).unwrap();
    assert!(started.elapsed().as_secs() < 2);
}

#[test]
fn hostile_style_sheets_end() {
    // a long descendant chain on a deep tree
    let sel = "g ".repeat(8);
    let open = "<g>".repeat(200);
    let close = "</g>".repeat(200);
    let src = format!("<svg><style>{sel}rect {{ fill: red }} {}</style>{open}<rect width='1' height='1'/>{close}</svg>", ".a{fill:blue}".repeat(5000));
    let started = rf_util::time::Instant::now();
    let _ = parse(&src).unwrap();
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn fuzz_feature_documents() {
    let seeds = [
        r##"<svg viewBox="0 0 24 24"><style>.a{fill:var(--x,red)} g>.b{stroke:#00f}</style><defs><clipPath id="c"><circle r="5"/></clipPath><mask id="m"><rect width="9" height="9" fill="#fff"/></mask><filter id="f"><feGaussianBlur stdDeviation="1"/><feOffset dx="1"/><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><g class="a" clip-path="url(#c)" mask="url(#m)" filter="url(#f)" opacity=".5"><rect class="b" width="5" height="5"/><circle r="2"/></g></svg>"##,
        r##"<svg><marker id="k" viewBox="0 0 2 2" refX="1" orient="auto"><path d="M0 0L2 1L0 2z"/></marker><pattern id="p" width=".5" height=".5"><circle r="1"/></pattern><path d="M0 0L5 5Q9 0 9 9" fill="url(#p)" stroke="red" marker-end="url(#k)"/><text x="1 2" y="3">a<tspan dy="2">b</tspan></text><switch><rect width="1" height="1"/></switch><image href="data:image/png;base64,AAAA" width="2" height="2"/></svg>"##,
    ];
    let pool: Vec<char> = "<>/=\"' &;#()-+.,:{}%0123456789abcdefgrstuvxyz \n".chars().collect();
    let mut rng = Lcg(98765);
    for round in 0..4000 {
        let mut chars: Vec<char> = seeds[round % seeds.len()].chars().collect();
        for _ in 0..1 + rng.below(6) {
            match rng.below(3) {
                0 => {
                    let i = rng.below(chars.len());
                    chars[i] = pool[rng.below(pool.len())];
                }
                1 => {
                    let i = rng.below(chars.len() + 1);
                    chars.insert(i, pool[rng.below(pool.len())]);
                }
                _ => {
                    if chars.len() > 1 {
                        let i = rng.below(chars.len());
                        chars.remove(i);
                    }
                }
            }
        }
        let s: String = chars.into_iter().collect();
        let _ = parse(&s);
    }
}
