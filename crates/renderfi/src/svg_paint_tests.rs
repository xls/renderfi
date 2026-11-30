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
