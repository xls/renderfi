//! CSS paint values of SVG pictures (`fill`, `stroke`, `stroke-width` ...;
//! rf_core::svg_paint) and `transform-box`.

use crate::Ui;
use rf_core::svg_paint::{SvgColor, SvgPaint};

/// An icon in the way of lucide and feather: no fill, the stroke from the
/// root element. One line across the middle, 4 units thick.
const LINE_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="4"><path d="M0 12 L24 12"/></svg>"#;

/// A square with no paint of its own: black, the SVG default.
const PLAIN_SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>"#;

/// A square that has a fill of its own (green).
const GREEN_SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#00ff00"/></svg>"##;

/// A window of 48 x 48 with one svg node of 24 x 24 at 0,0 inside a box
/// with class `p`; the svg has class `i`.
fn icon(css: &str, src: &str) -> (Ui, crate::NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.add(None, "box", "align-items: flex-start; color: #ff0000").unwrap();
    ui.set(root, "class", "p").unwrap();
    let svg = ui.add(Some(root), "svg", "width: 24; height: 24").unwrap();
    ui.set(svg, "class", "i").unwrap();
    ui.set(svg, "src", src).unwrap();
    ui.set_root(root).unwrap();
    (ui, svg)
}

fn px(ui: &mut Ui, x: u32, y: u32) -> u32 {
    ui.render(48, 48, 1.0).pixel(x, y)
}

#[test]
fn the_values_are_read_and_inherited() {
    let (mut ui, svg) = icon(".p { stroke: #00ff00; stroke-width: 3px; fill: none; stroke-dasharray: 4, 2; paint-order: stroke } .i { fill-opacity: 50%; stroke-linecap: round; fill-rule: evenodd; stroke-miterlimit: 2; stroke-dashoffset: 1em }", LINE_ICON);
    ui.update(48.0, 48.0);
    assert!(ui.take_warnings().is_empty());
    let p = SvgPaint::of(ui.layout(svg).unwrap().style.text.svg_paint());
    assert_eq!(p.stroke, SvgColor::Color(0xff00_ff00));
    assert_eq!(p.fill, SvgColor::None);
    assert_eq!((p.stroke_width, p.fill_opacity, p.cap, p.even_odd, p.miter, p.dash_offset), (3.0, 0.5, 1, true, 2.0, 13.0));
    assert_eq!(&*p.dash, "4 2");
    assert!(p.stroke_first);
    // the node's own values, and the ones it inherits
    let own = SvgPaint::FILL_OPACITY | SvgPaint::LINECAP | SvgPaint::FILL_RULE | SvgPaint::MITERLIMIT | SvgPaint::DASHOFFSET;
    assert_eq!(p.own, own);
    assert_eq!(p.set & !own, SvgPaint::STROKE | SvgPaint::STROKE_WIDTH | SvgPaint::FILL | SvgPaint::DASHARRAY | SvgPaint::PAINT_ORDER);
    // a node that sets none of them has none
    let root = ui.context().root().unwrap();
    assert_eq!(SvgPaint::of(ui.layout(root).unwrap().style.text.svg_paint()).own, SvgPaint::STROKE | SvgPaint::STROKE_WIDTH | SvgPaint::FILL | SvgPaint::DASHARRAY | SvgPaint::PAINT_ORDER);
}

#[test]
fn bad_values_are_a_warning_and_change_nothing() {
    let (mut ui, svg) = icon(".i { stroke: banana; stroke-width: -2px; stroke-linecap: pointy; fill-opacity: lots }", LINE_ICON);
    ui.update(48.0, 48.0);
    assert_eq!(ui.layout(svg).unwrap().style.text.svg_paint(), 0);
}

#[test]
fn css_on_the_svg_node_wins_over_the_root_attributes() {
    // the stroke attribute is currentColor (the node's red)
    let (mut ui, _) = icon("", LINE_ICON);
    assert_eq!(px(&mut ui, 12, 12), 0xffff_0000);
    // CSS on the svg node wins over the attribute, as on the web
    let (mut ui, _) = icon(".i { stroke: #0000ff }", LINE_ICON);
    assert_eq!(px(&mut ui, 12, 12), 0xff00_00ff);
    // a width of the node's own: the line is 8 units thick (rows 8 to 16)
    let (mut ui, _) = icon(".i { stroke-width: 8 }", LINE_ICON);
    assert_eq!(px(&mut ui, 12, 9), 0xffff_0000);
    let (mut ui, _) = icon("", LINE_ICON);
    assert_ne!(px(&mut ui, 12, 9), 0xffff_0000);
    // stroke: none takes the line away
    let (mut ui, _) = icon(".i { stroke: none }", LINE_ICON);
    let s = ui.render(48, 48, 1.0);
    assert_eq!(s.pixel(12, 12), s.pixel(40, 40));
}

#[test]
fn an_inherited_value_loses_to_the_root_attributes_and_reaches_plain_shapes() {
    // inherited from the parent: the root's stroke attribute wins
    let (mut ui, _) = icon(".p { stroke: #0000ff }", LINE_ICON);
    assert_eq!(px(&mut ui, 12, 12), 0xffff_0000);
    // a shape without paint takes the inherited fill
    let (mut ui, _) = icon(".p { fill: #0000ff }", PLAIN_SQUARE);
    assert_eq!(px(&mut ui, 4, 4), 0xff00_00ff);
    // currentColor is the color of the svg node
    let (mut ui, _) = icon(".p { fill: currentColor } .i { color: #00ffff }", PLAIN_SQUARE);
    assert_eq!(px(&mut ui, 4, 4), 0xff00_ffff);
    // a shape with a fill of its own keeps it
    let (mut ui, _) = icon(".p { fill: #0000ff } .i { fill: #0000ff }", GREEN_SQUARE);
    assert_eq!(px(&mut ui, 4, 4), 0xff00_ff00);
}

#[test]
fn fill_opacity_and_a_gradient_of_the_picture() {
    let (mut ui, _) = icon(".i { fill: #0000ff; fill-opacity: 0 }", PLAIN_SQUARE);
    let s = ui.render(48, 48, 1.0);
    assert_eq!(s.pixel(4, 4), s.pixel(40, 40));
    let grad = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><linearGradient id="g"><stop offset="0" stop-color="#00ff00"/><stop offset="1" stop-color="#00ff00"/></linearGradient></defs><rect width="24" height="24"/></svg>"##;
    let (mut ui, _) = icon(".i { fill: url(#g) }", grad);
    assert_eq!(px(&mut ui, 4, 4), 0xff00_ff00);
}

#[test]
fn hover_changes_the_stroke_and_a_transition_moves_it() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".i { stroke: #000000; transition: stroke 100ms linear } .i:hover { stroke: #ffffff }").unwrap();
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    let svg = ui.add(Some(root), "svg", "width: 24; height: 24").unwrap();
    ui.set(svg, "class", "i").unwrap();
    ui.set(svg, "src", LINE_ICON).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    assert_eq!(ui.render(48, 48, 1.0).pixel(12, 12), 0xff00_0000);
    ui.input(crate::Input::PointerMove { x: 12.0, y: 12.0 });
    // (the transition starts with the frame that sees the hover)
    ui.set_time(0.1);
    ui.render(48, 48, 1.0);
    ui.set_time(0.15);
    let mid = ui.render(48, 48, 1.0).pixel(12, 12);
    let g = (mid >> 8) & 0xff;
    assert!((0x60..0xa0).contains(&g), "halfway gray: {mid:08x}");
    ui.set_time(0.3);
    assert_eq!(ui.render(48, 48, 1.0).pixel(12, 12), 0xffff_ffff);
}

#[test]
fn the_stroke_width_animates_with_keyframes() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", "@keyframes draw { from { stroke-width: 0 } to { stroke-width: 8 } } .i { animation: draw 1s linear forwards }").unwrap();
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    let svg = ui.add(Some(root), "svg", "width: 24; height: 24").unwrap();
    ui.set(svg, "class", "i").unwrap();
    ui.set(svg, "src", LINE_ICON).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(48.0, 48.0);
    ui.set_time(0.5);
    ui.update(48.0, 48.0);
    let p = SvgPaint::of(ui.layout(svg).unwrap().style.text.svg_paint());
    assert!((p.stroke_width - 4.0).abs() < 0.5, "{}", p.stroke_width);
    // every frame of the animation makes a picture; the SVG keeps a few
    for i in 0..20 {
        ui.set_time(0.5 + i as f64 * 0.02);
        ui.render(48, 48, 1.0);
    }
    let Some(crate::vectors::Graphic::Vector(v)) = ui.layout(svg).unwrap().image() else { panic!("no picture") };
    assert!(v.styled_count() <= crate::vectors::MOST_STYLED);
}

#[test]
fn inline_svg_markup_takes_the_page_css() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".icon { stroke: #00ff00; stroke-width: 6 }").unwrap();
    let root = ui
        .load_markup(r#"<box style="align-items: flex-start; color: #ff0000"><svg class="icon" style="width: 24; height: 24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M0 12 L24 12"/></svg></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(48, 48, 1.0);
    assert_eq!(s.pixel(12, 12), 0xff00_ff00);
    assert_eq!(s.pixel(12, 10), 0xff00_ff00);
}

#[test]
fn a_change_of_class_draws_like_a_fresh_ui() {
    // incremental: the class comes after the first frame
    let css = ".on { stroke: #0000ff; stroke-width: 6 }";
    let (mut a, svg) = icon(css, LINE_ICON);
    a.render(48, 48, 1.0);
    a.set(svg, "class", "i on").unwrap();
    let late = a.render(48, 48, 1.0);
    // full: it is there from the start
    let mut b = Ui::with_threads(1);
    b.set_stylesheet("t", css).unwrap();
    let root = b.add(None, "box", "align-items: flex-start; color: #ff0000").unwrap();
    b.set(root, "class", "p").unwrap();
    let s = b.add(Some(root), "svg", "width: 24; height: 24").unwrap();
    b.set(s, "class", "i on").unwrap();
    b.set(s, "src", LINE_ICON).unwrap();
    b.set_root(root).unwrap();
    let fresh = b.render(48, 48, 1.0);
    for y in 0..48 {
        for x in 0..48 {
            assert_eq!(late.pixel(x, y), fresh.pixel(x, y), "{x},{y}");
        }
    }
    assert_eq!(late.pixel(12, 10), 0xff00_00ff);
}

#[test]
fn transform_box_content_box_moves_the_origin() {
    // scale(2) around the top left corner of the box (0,0), or of its
    // content box (10,10): the red box reaches 40 or 30
    let draw = |tb: &str| {
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "align-items: flex-start").unwrap();
        ui.add(Some(root), "box", &format!("width: 20; height: 20; padding: 10; background-color: #ff0000; transform: scale(2); transform-origin: 0 0; transform-box: {tb}")).unwrap();
        ui.set_root(root).unwrap();
        ui.render(48, 48, 1.0).pixel(35, 35)
    };
    assert_eq!(draw("border-box"), 0xffff_0000);
    assert_eq!(draw("view-box"), 0xffff_0000);
    assert_ne!(draw("content-box"), 0xffff_0000);
    assert_ne!(draw("fill-box"), 0xffff_0000);
}

/// Two lines, 4 units thick: one at y 6 with a stroke attribute of its
/// own (green), one at y 18 with class `accent` and no stroke of its own
/// (the root's currentColor), and a third at y 12 with a `style`
/// attribute (yellow).
const TWO_LINES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="4"><g><path id="top" d="M0 6 L24 6" stroke="#00ff00"/><path d="M0 12 L24 12" style="stroke: #ffff00"/></g><path class="accent" d="M0 18 L24 18"/></svg>"##;

#[test]
fn page_rules_reach_the_shapes_inside() {
    // the page's rule wins over the presentation attribute and loses to
    // the style attribute, as on the web
    let (mut ui, _) = icon(".i path { stroke: #0000ff }", TWO_LINES);
    assert_eq!((px(&mut ui, 12, 6), px(&mut ui, 12, 12), px(&mut ui, 12, 18)), (0xff00_00ff, 0xffff_ff00, 0xff00_00ff));
    assert!(ui.take_warnings().is_empty());
    // a class, an id, an attribute, a child combinator, and `svg` before it
    let (mut ui, _) = icon("svg .accent { stroke: #0000ff } #top { stroke: #ffffff }", TWO_LINES);
    assert_eq!((px(&mut ui, 12, 6), px(&mut ui, 12, 18)), (0xffff_ffff, 0xff00_00ff));
    let (mut ui, _) = icon(".p .i > g > path[stroke] { stroke: #0000ff }", TWO_LINES);
    assert_eq!((px(&mut ui, 12, 6), px(&mut ui, 12, 18)), (0xff00_00ff, 0xffff_0000));
    // a rule that does not match: the picture as it is
    let (mut ui, _) = icon(".nope path { stroke: #0000ff }", TWO_LINES);
    assert_eq!((px(&mut ui, 12, 6), px(&mut ui, 12, 18)), (0xff00_ff00, 0xffff_0000));
    // currentColor is the node's color, var() the node's variables
    let (mut ui, _) = icon(".p { --c: #0000ff } .i .accent { stroke: var(--c) } .i #top { stroke: currentColor; stroke-width: 8 }", TWO_LINES);
    assert_eq!((px(&mut ui, 12, 3), px(&mut ui, 12, 18)), (0xffff_0000, 0xff00_00ff));
}

#[test]
fn hover_on_the_svg_node_restyles_its_shapes() {
    let (mut ui, svg) = icon(".i:hover .accent { stroke: #ffffff } .i path:hover { stroke: #0000ff }", TWO_LINES);
    assert_eq!(px(&mut ui, 12, 18), 0xffff_0000);
    ui.input(crate::Input::PointerMove { x: 12.0, y: 18.0 });
    assert_eq!(px(&mut ui, 12, 18), 0xffff_ffff, "svg:hover reaches the shape");
    assert_eq!(px(&mut ui, 12, 6), 0xff00_ff00, ":hover on one shape does not match (no shape has states)");
    ui.input(crate::Input::PointerMove { x: 40.0, y: 40.0 });
    assert_eq!(px(&mut ui, 12, 18), 0xffff_0000);
    // back and forth: the pictures of both states are kept
    for _ in 0..3 {
        ui.input(crate::Input::PointerMove { x: 12.0, y: 18.0 });
        ui.render(48, 48, 1.0);
        ui.input(crate::Input::PointerMove { x: 40.0, y: 40.0 });
        ui.render(48, 48, 1.0);
    }
    let Some(crate::vectors::Graphic::Vector(v)) = ui.layout(svg).unwrap().image() else { panic!("no picture") };
    assert!(v.styled_count() <= 2, "{}", v.styled_count());
}

#[test]
fn a_class_for_the_shapes_draws_like_a_fresh_ui() {
    let css = ".on .accent { stroke: #0000ff; stroke-width: 8 } .on g path { stroke: #ffffff }";
    let (mut a, svg) = icon(css, TWO_LINES);
    a.render(48, 48, 1.0);
    a.set(svg, "class", "i on").unwrap();
    let late = a.render(48, 48, 1.0);
    let (mut b, s) = icon(css, TWO_LINES);
    b.set(s, "class", "i on").unwrap();
    let fresh = b.render(48, 48, 1.0);
    for y in 0..48 {
        for x in 0..48 {
            assert_eq!(late.pixel(x, y), fresh.pixel(x, y), "{x},{y}");
        }
    }
    assert_eq!((late.pixel(12, 16), late.pixel(12, 6), late.pixel(12, 12)), (0xff00_00ff, 0xffff_ffff, 0xffff_ff00));
    // and back
    a.set(svg, "class", "i").unwrap();
    assert_eq!(a.render(48, 48, 1.0).pixel(12, 18), 0xffff_0000);
}

#[test]
fn inline_svg_markup_shapes_take_the_page_css() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".icon circle { fill: currentColor } .icon .bar { stroke: #0000ff }").unwrap();
    let root = ui
        .load_markup(r##"<box style="align-items: flex-start; color: #ff0000"><svg class="icon" style="width: 24; height: 24" viewBox="0 0 24 24"><circle cx="6" cy="6" r="4" fill="#00ff00"/><path class="bar" d="M0 18 L24 18" stroke="#00ff00" stroke-width="4"/></svg></box>"##)
        .unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(48, 48, 1.0);
    assert_eq!((s.pixel(6, 6), s.pixel(12, 18)), (0xffff_0000, 0xff00_00ff));
}


/// An inline `<svg>` takes its size from the page's CSS over its `width`
/// and `height` attributes (they are hints, as on the web); one side and
/// the viewBox keep the aspect; without any size it is 300 x 150.
#[test]
fn inline_svg_is_sized_by_css_over_its_attributes() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".icon { width: 30px; height: 20px } .wide { width: 48px }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="align-items: flex-start; flex-direction: column">
              <svg id="css" class="icon" viewBox="0 0 24 24" width="24" height="24"><path d="M0 12 L24 12" stroke="red"/></svg>
              <svg id="attrs" viewBox="0 0 24 24" width="24" height="24"><path d="M0 12 L24 12" stroke="red"/></svg>
              <svg id="aspect" class="wide" viewBox="0 0 24 12"><path d="M0 6 L24 6" stroke="red"/></svg>
              <svg id="one" width="40" viewBox="0 0 20 10"><path d="M0 5 L20 5" stroke="red"/></svg>
              <svg id="none"><path d="M0 5 L20 5" stroke="red"/></svg>
              <svg id="inline" class="icon" width="24" height="24" style="width: 10px; height: 10px"><path d="M0 5 L20 5" stroke="red"/></svg>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    let size = |ui: &Ui, id: &str| {
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        (r.width, r.height)
    };
    assert_eq!(size(&ui, "css"), (30.0, 20.0), "CSS wins over the attributes");
    assert_eq!(size(&ui, "attrs"), (24.0, 24.0), "the attributes without CSS");
    assert_eq!(size(&ui, "aspect"), (48.0, 24.0), "one side and the viewBox");
    assert_eq!(size(&ui, "one"), (40.0, 20.0), "one attribute and the viewBox");
    assert_eq!(size(&ui, "none"), (300.0, 150.0), "no size at all");
    assert_eq!(size(&ui, "inline"), (10.0, 10.0), "the style attribute wins over the sheet");
    // a new class later: the same as from the start
    let attrs = ui.find("attrs").unwrap();
    ui.set(attrs, "class", "icon").unwrap();
    ui.update(400.0, 600.0);
    assert_eq!(size(&ui, "attrs"), (30.0, 20.0));
}

/// A shape rule with `var()` follows a change of the variable (a progress
/// ring: `stroke-dashoffset: var(--p)`), set on the svg node or above it.
#[test]
fn shape_rules_follow_a_change_of_a_variable() {
    let (mut ui, svg) = icon(".i .accent { stroke: var(--c, #00ff00) }", TWO_LINES);
    assert_eq!(px(&mut ui, 12, 18), 0xff00_ff00);
    let root = ui.context().node(svg).unwrap().parent.unwrap();
    ui.set_css_var(root, "--c", Some("#0000ff")).unwrap();
    assert_eq!(px(&mut ui, 12, 18), 0xff00_00ff, "a variable of a node above");
    ui.set_css_var(svg, "--c", Some("#ffffff")).unwrap();
    assert_eq!(px(&mut ui, 12, 18), 0xffff_ffff, "a variable of the svg node");
    ui.set_style(svg, "--c: #000000").unwrap();
    assert_eq!(px(&mut ui, 12, 18), 0xff00_0000, "set_style");
}

/// dump_tree lists the elements of an inline svg's picture under the
/// node, marked with `~` (they are not nodes), with their boxes in page
/// coordinates: after the viewBox, the transforms and the page's CSS.
#[test]
fn dump_tree_shows_the_elements_of_an_inline_svg() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".mood .mood-white { stroke-width: 2 }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="align-items: flex-start; padding: 10px">
              <svg id="m" class="mood" style="width: 40px; height: 40px; padding: 5px" viewBox="0 0 20 20">
                <defs><circle id="dot" r="1"/></defs>
                <g class="mood-body" transform="translate(2 4)">
                  <circle class="mood-white" cx="5" cy="5" r="3" fill="white" stroke="black"/>
                  <circle id="p" class="mood-pupil look" cx="5" cy="5" r="1"/>
                </g>
              </svg>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let dump = ui.dump_tree();
    let lines: Vec<&str> = dump.lines().filter(|l| l.trim_start().starts_with('~')).collect();
    // the content box is at 15,15 and 30 x 30 (border-box): one unit is
    // 1.5 px; the white's stroke of 2 from the page's CSS is not in its
    // box (getBoundingClientRect gives the fill geometry)
    assert_eq!(lines, ["    ~ g .mood-body [21 24 9x9]", "      ~ circle .mood-white [21 24 9x9]", "      ~ circle #p .mood-pupil .look [24 27 3x3]"], "{dump}");
    // right under the svg node, one level deeper
    let at = dump.lines().position(|l| l.trim_start().starts_with("svg #m")).unwrap();
    assert_eq!(dump.lines().nth(at + 1), Some(lines[0]));
}

/// A progress ring: `stroke-dasharray` and `stroke-dashoffset` on a
/// circle of an inline svg, written (1), bound to data (2), or through
/// custom properties of the svg node read with var() in the circle's
/// style (3). All three draw 30% of the ring, as in Chromium, and follow
/// a new value of the data.
#[test]
fn bound_and_var_values_of_shapes_draw_and_follow_the_data() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("pw", "289.03");
    ui.set_data("kind", "202.32");
    let root = ui
        .load_markup(
            r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><head><style>
body { margin: 20px; background: #fff; display: flex; gap: 20px; width: 420px; }
svg { width: 120px; height: 120px; transform: rotate(-90deg); }
circle { fill: none; stroke-width: 5; }
.track { stroke: rgb(0 0 0 / .2); }
.fill { stroke: #000; stroke-linecap: round; }
</style></head>
<body>
  <svg id="a" viewBox="0 0 100 100"><circle cx="50" cy="50" r="46" class="track"/><circle cx="50" cy="50" r="46" class="fill" stroke-dasharray="289.03" stroke-dashoffset="202.32"/></svg>
  <svg id="b" viewBox="0 0 100 100"><circle cx="50" cy="50" r="46" class="track"/><circle cx="50" cy="50" r="46" class="fill" stroke-dasharray={pw} stroke-dashoffset={kind}/></svg>
  <svg id="c" viewBox="0 0 100 100" --dash={pw} --off={kind}><circle cx="50" cy="50" r="46" class="track"/><circle cx="50" cy="50" r="46" class="fill" style="stroke-dasharray: var(--dash); stroke-dashoffset: var(--off)"/></svg>
</body></html>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    // darkness on the ring of svg `id`, `deg` degrees clockwise from the top
    let dark = |ui: &mut Ui, id: &str, deg: f32| {
        ui.update(460.0, 160.0);
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        let (cx, cy, rad) = (r.x + r.width / 2.0, r.y + r.height / 2.0, 46.0 * 1.2);
        let a = deg.to_radians();
        let s = ui.render(460, 160, 1.0);
        let p = s.pixel((cx + rad * a.sin()) as u32, (cy - rad * a.cos()) as u32);
        (p & 0xff) < 100
    };
    for id in ["a", "b", "c"] {
        assert!(dark(&mut ui, id, 54.0), "#{id}: the 30% from the top is drawn");
        assert!(!dark(&mut ui, id, 200.0), "#{id}: the rest is the track");
        assert!(!dark(&mut ui, id, 300.0), "#{id}: the rest is the track");
    }
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    // the whole ring: the bound and var() rings follow the data
    ui.set_data("kind", "0");
    for id in ["b", "c"] {
        assert!(dark(&mut ui, id, 200.0) && dark(&mut ui, id, 300.0), "#{id} follows the data");
    }
    assert!(!dark(&mut ui, "a", 200.0));
}
