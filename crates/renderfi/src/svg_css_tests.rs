//! The page's CSS on the elements inside an inline svg (svg_shapes.rs,
//! animate/shapes.rs): display, visibility, opacity, transforms with
//! their box and origin, custom properties, the order of the cascade, class
//! changes above the svg, transitions and keyframe animations.

use crate::Ui;
use rf_core::svg_paint::SvgPaint;

const BLACK: u32 = 0xff00_0000;

/// A page of the HTML preset with `css` and the markup `body`, laid out in
/// a window of `w` x `h` at time 0. An svg is a block (no line around it).
fn page(css: &str, body: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let src = format!("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html><head><style>body {{ margin: 0; background: #ffffff }} svg {{ display: block }} {css}</style></head><body>{body}</body></html>");
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(w, h);
    ui
}

/// The `~` lines of the dump (the elements of the pictures), trimmed.
fn shape_lines(ui: &Ui) -> Vec<String> {
    ui.dump_tree().lines().map(str::trim).filter(|l| l.starts_with('~')).map(str::to_string).collect()
}

/// The value the picture of svg `#id` gets for property `name` of
/// element `el` (the last one: it wins), with a `!` in front when it wins
/// over the style attribute too.
fn shape_value(ui: &Ui, id: &str, el: u32, name: &str) -> Option<String> {
    let p = SvgPaint::of(ui.layout(ui.find(id).unwrap()).unwrap().style.text.svg_paint());
    let decls = p.shape_declarations();
    let own = decls.iter().find(|d| d.0 == el)?;
    own.1.iter().rev().find(|(n, _)| n.trim_start_matches('!') == name).map(|(_, v)| v.clone())
}

/// The probe of the port (gap 30, `tests/web_probes/svg-css-rules.rfml`)
/// with Chromium's numbers: `display: none` from a page rule hides a
/// rect (its box is [0 0 0x0]), a CSS transform with `transform-box:
/// view-box` moves a group 10 units (20 px), a rule paints a fill green.
#[test]
fn page_rules_hide_move_and_paint_shapes_as_in_chromium() {
    let css = ".m .hid { display: none; } .m .moved { transform: translate(10px, 0); transform-box: view-box; transform-origin: 0 0; } .m .painted { fill: rgb(0, 128, 0); }";
    let body = r#"<svg class="m" viewBox="0 0 50 50" width="100" height="100"><rect class="hid" x="0" y="0" width="10" height="10"/><g class="moved"><rect class="mv" x="0" y="20" width="10" height="10"/></g><rect class="painted" x="30" y="30" width="10" height="10"/></svg>"#;
    let mut ui = page(css, body, 412.0, 300.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    assert_eq!(shape_lines(&ui), ["~ rect .hid [0 0 0x0]", "~ g .moved [20 40 20x20]", "~ rect .mv [20 40 20x20]", "~ rect .painted [60 60 20x20]"]);
    let s = ui.render(412, 300, 1.0);
    assert_eq!(s.pixel(10, 10), 0xffff_ffff, "the hidden rect is not drawn");
    assert_eq!(s.pixel(10, 50), 0xffff_ffff, "the moved rect left x 0");
    assert_eq!(s.pixel(30, 50), BLACK, "the moved rect is at x 20");
    assert_eq!(s.pixel(70, 70), 0xff00_8000, "the fill from the rule");
}

/// `display: inline` and `block` do nothing to an element of a picture;
/// `visibility: hidden` hides it but keeps its box (getBoundingClientRect
/// gives it), `opacity` from a rule fades it.
#[test]
fn display_visibility_and_opacity_from_rules() {
    let css = ".m .a { display: inline } .m .b { display: block } .m .c { visibility: hidden } .m .d { opacity: 0.5 }";
    let body = r#"<svg class="m" viewBox="0 0 40 10" width="40" height="10"><rect class="a" x="0" width="10" height="10"/><rect class="b" x="10" width="10" height="10"/><rect class="c" x="20" width="10" height="10"/><rect class="d" x="30" width="10" height="10"/></svg>"#;
    let mut ui = page(css, body, 100.0, 50.0);
    assert_eq!(shape_lines(&ui), ["~ rect .a [0 0 10x10]", "~ rect .b [10 0 10x10]", "~ rect .c [20 0 10x10]", "~ rect .d [30 0 10x10]"]);
    let s = ui.render(100, 50, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(15, 5), s.pixel(25, 5)), (BLACK, BLACK, 0xffff_ffff));
    let half = s.pixel(35, 5) & 0xff;
    assert!((120..=135).contains(&half), "{half}");
}

/// `transform-origin` with `transform-box: fill-box` turns around the
/// shape's own box (`50% 50%`, `center`, px), and its corner without an
/// origin (the SVG default is `0 0`); with the view box, `50%` is half of
/// the viewBox.
#[test]
fn transform_origin_with_the_box_of_the_shape_or_the_picture() {
    let css = ".m .s { transform: scale(2) } .m .f { transform-box: fill-box } .m .c50 { transform-origin: 50% 50% } .m .ck { transform-origin: center } .m .px { transform-origin: 5px 5px } .m .v { transform-box: view-box; transform-origin: 50% 0 }";
    let body = r#"<svg class="m" viewBox="0 0 100 100" width="100" height="100">
        <rect class="s f c50" x="10" y="10" width="10" height="10"/>
        <rect class="s f ck" x="40" y="10" width="10" height="10"/>
        <rect class="s f px" x="70" y="10" width="10" height="10"/>
        <rect class="s f" x="10" y="40" width="10" height="10"/>
        <rect class="s" x="10" y="35" width="5" height="5"/>
        <rect class="s v" x="40" y="35" width="5" height="5"/>
    </svg>"#;
    let ui = page(css, body, 200.0, 200.0);
    assert_eq!(
        shape_lines(&ui),
        [
            "~ rect .s .f .c50 [5 5 20x20]",
            "~ rect .s .f .ck [35 5 20x20]",
            "~ rect .s .f .px [65 5 20x20]",
            "~ rect .s .f [10 40 20x20]",
            "~ rect .s [20 70 10x10]",
            "~ rect .s .v [30 70 10x10]",
        ]
    );
}

/// The order of the cascade: a presentation attribute < a page rule < the
/// `style` attribute < an `!important` page rule.
#[test]
fn attributes_lose_to_rules_which_lose_to_the_style_attribute() {
    let css = ".m .r { fill: #00ff00 } .m .i { fill: #0000ff !important }";
    let body = r##"<svg class="m" viewBox="0 0 30 10" width="30" height="10"><rect class="r" fill="#ff0000" width="10" height="10"/><rect class="r" x="10" style="fill: #ffff00" width="10" height="10"/><rect class="r i" x="20" style="fill: #ffff00" width="10" height="10"/></svg>"##;
    let mut ui = page(css, body, 100.0, 50.0);
    let s = ui.render(100, 50, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(15, 5), s.pixel(25, 5)), (0xff00_ff00, 0xffff_ff00, 0xff00_00ff));
}

/// Custom properties reach the shapes: from the svg node and above, set by
/// a rule on a group (and inherited by the shapes in it), set on the shape
/// itself, with `calc()` in the value.
#[test]
fn custom_properties_of_the_svg_and_of_the_shapes() {
    let css = ".m { --c: #00ff00; --w: 2 } .m .g { --c: #0000ff } .m .a { fill: var(--c) } .m .b { --c: #ff00ff } .m .w { stroke: #000000; stroke-width: calc(var(--w) * 2) } .m .o { opacity: calc(var(--w) / 4) }";
    let body = r#"<svg id="s" class="m" viewBox="0 0 40 10" width="40" height="10"><rect class="a" width="10" height="10"/><g class="g"><rect class="a" x="10" width="10" height="10"/><rect class="a b" x="20" width="10" height="10"/></g><path class="w" d="M30 0 V10"/><rect class="o" x="35" width="5" height="10"/></svg>"#;
    let mut ui = page(css, body, 100.0, 50.0);
    let s = ui.render(100, 50, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(15, 5), s.pixel(25, 5)), (0xff00_ff00, 0xff00_00ff, 0xffff_00ff));
    assert_eq!(shape_value(&ui, "s", 5, "stroke-width").as_deref(), Some("4"));
    assert_eq!(shape_value(&ui, "s", 6, "opacity").as_deref(), Some("0.5"));
    // a new value of the svg's variable from code
    let svg = ui.find("s").unwrap();
    ui.set_css_var(svg, "--c", Some("#ff0000")).unwrap();
    let s = ui.render(100, 50, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(15, 5)), (0xffff_0000, 0xff00_00ff));
}

/// The parts of a character, shown, hidden and moved by mood classes on a
/// node above the svg (as litty's mood.css does): a class set later draws
/// as a fresh page with that class, and back.
#[test]
fn mood_classes_on_an_ancestor_restyle_the_picture() {
    let css = ".face .shut { display: none } .sleepy .face .open { display: none } .sleepy .face .shut { display: inline } .left .face .pupil { transform: translate(-4px, 0) } .mirror .face .body { transform: scaleX(-1); transform-box: view-box; transform-origin: 50% 0 }";
    let body = |mood: &str| {
        format!(
            r##"<div id="host" class="{mood}"><svg id="s" class="face" viewBox="0 0 40 20" width="80" height="40"><g class="body"><rect x="0" width="10" height="20" fill="#0000ff"/></g><g class="open"><rect x="16" y="4" width="8" height="8" fill="#ffffff" stroke="#000000"/><rect class="pupil" x="18" y="6" width="4" height="4"/></g><rect class="shut" x="16" y="14" width="8" height="2"/></svg></div>"##
        )
    };
    let render = |ui: &mut Ui| ui.render(100, 50, 1.0);
    let mut late = page(css, &body(""), 100.0, 50.0);
    let plain = render(&mut late);
    assert_eq!(plain.pixel(40, 13), BLACK, "the pupil");
    assert_eq!(plain.pixel(40, 30), 0xffff_ffff, "the shut eye is hidden");
    assert_eq!(plain.pixel(5, 5), 0xff00_00ff, "the body on the left");
    for mood in ["sleepy", "left", "mirror", "sleepy left mirror", ""] {
        let host = late.find("host").unwrap();
        late.set(host, "class", mood).unwrap();
        let a = render(&mut late);
        let mut fresh = page(css, &body(mood), 100.0, 50.0);
        let b = render(&mut fresh);
        for y in 0..50 {
            for x in 0..100 {
                assert_eq!(a.pixel(x, y), b.pixel(x, y), "{mood}: {x},{y}");
            }
        }
        assert_eq!(shape_lines(&late), shape_lines(&fresh), "{mood}");
    }
    let mut ui = page(css, &body("sleepy left mirror"), 100.0, 50.0);
    let s = render(&mut ui);
    assert_eq!(s.pixel(40, 13), 0xffff_ffff, "sleepy: the open eye is hidden");
    assert_eq!(s.pixel(40, 30), BLACK, "sleepy: the shut eye shows");
    assert_eq!((s.pixel(5, 5), s.pixel(75, 5)), (0xffff_ffff, 0xff00_00ff), "mirror: the body on the right");
    let lines = shape_lines(&ui);
    assert!(lines.contains(&"~ g .open [0 0 0x0]".to_string()), "{lines:?}");
}

/// A progress ring as litty has it: `stroke-dashoffset` from a custom
/// property with `calc()`, changed from code, with a transition. Half way
/// the dash is half way; at the end the picture is the one of a fresh page
/// with the new value, and nothing moves any more (no picture is made in
/// an idle frame).
#[test]
fn a_ring_with_a_dash_offset_from_a_variable_moves_in_a_transition() {
    let css = ".ring { --p: 30 } .fill { fill: none; stroke: #000000; stroke-width: 10; stroke-dasharray: 100; stroke-dashoffset: calc(100 - var(--p)); transition: stroke-dashoffset 1s linear }";
    let body = |p: &str| format!(r#"<svg id="s" class="ring" viewBox="0 0 100 10" width="100" height="10" style="--p: {p}"><path class="fill" d="M0 5 H100"/></svg>"#);
    let drawn = |ui: &mut Ui, x: u32| ui.render(120, 20, 1.0).pixel(x, 5) == BLACK;
    let mut ui = page(css, &body("30"), 120.0, 20.0);
    assert_eq!(shape_value(&ui, "s", 1, "stroke-dashoffset").as_deref(), Some("70"));
    assert!(drawn(&mut ui, 25) && !drawn(&mut ui, 35));
    assert!(!ui.is_animating());
    let svg = ui.find("s").unwrap();
    ui.set_time(10.0);
    ui.set_style(svg, "--p: 50").unwrap();
    ui.update(120.0, 20.0);
    assert!(ui.is_animating(), "the transition runs");
    assert!(drawn(&mut ui, 25) && !drawn(&mut ui, 35), "it starts where it was");
    ui.set_time(10.5);
    ui.update(120.0, 20.0);
    assert_eq!(shape_value(&ui, "s", 1, "stroke-dashoffset").as_deref(), Some("60"));
    assert!(drawn(&mut ui, 35) && !drawn(&mut ui, 45), "half way: 40");
    ui.set_time(11.5);
    ui.update(120.0, 20.0);
    ui.update(120.0, 20.0);
    assert!(!ui.is_animating(), "the transition is over");
    let mut fresh = page(css, &body("50"), 120.0, 20.0);
    let (a, b) = (ui.render(120, 20, 1.0), fresh.render(120, 20, 1.0));
    for x in 0..120 {
        assert_eq!(a.pixel(x, 5), b.pixel(x, 5), "{x}");
    }
    assert!(drawn(&mut ui, 45) && !drawn(&mut ui, 55));
    // idle: the picture is not made again
    let paint = ui.layout(svg).unwrap().style.text.svg_paint();
    let Some(crate::vectors::Graphic::Vector(v)) = ui.layout(svg).unwrap().image().cloned() else { panic!("no picture") };
    let before = v.styled_count();
    for t in 0..5 {
        ui.set_time(12.0 + t as f64);
        ui.update(120.0, 20.0);
    }
    assert_eq!(ui.layout(svg).unwrap().style.text.svg_paint(), paint);
    assert_eq!(v.styled_count(), before);
    // a turn back half way goes back from where it is
    ui.set_style(svg, "--p: 30").unwrap();
    ui.set_time(20.0);
    ui.update(120.0, 20.0);
    ui.set_time(20.5);
    ui.update(120.0, 20.0);
    assert_eq!(shape_value(&ui, "s", 1, "stroke-dashoffset").as_deref(), Some("60"));
    ui.set_style(svg, "--p: 50").unwrap();
    ui.update(120.0, 20.0);
    assert_eq!(shape_value(&ui, "s", 1, "stroke-dashoffset").as_deref(), Some("60"));
}

/// A pupil that moves with a transition of its transform when a class of
/// a node above changes, and a tag that stamps in with a keyframe
/// animation (`transform-box: fill-box`, origin in its middle), as the
/// wordmark's BETA tag.
#[test]
fn transforms_of_shapes_move_in_transitions_and_keyframes() {
    let css = ".face .pupil { transition: transform 1s linear } .left .face .pupil { transform: translate(-10px, 0) } .tag { transform-box: fill-box; transform-origin: 50% 50%; animation: stamp 1s linear both } @keyframes stamp { from { transform: scale(3); opacity: 0 } to { transform: none; opacity: 1 } }";
    let body = r#"<div id="host"><svg id="s" class="face" viewBox="0 0 100 20" width="100" height="20"><rect class="pupil" x="40" y="0" width="10" height="10"/><rect class="tag" x="70" y="5" width="10" height="10"/></svg></div>"#;
    let mut ui = page(css, body, 120.0, 40.0);
    // the tag at its start: three times as big around its middle, unseen
    assert_eq!(shape_value(&ui, "s", 2, "transform").as_deref(), Some("scale(3, 3)"));
    assert_eq!(shape_value(&ui, "s", 2, "opacity").as_deref(), Some("0"));
    assert!(ui.is_animating());
    ui.set_time(0.5);
    ui.update(120.0, 40.0);
    assert_eq!(shape_value(&ui, "s", 2, "transform").as_deref(), Some("scale(2, 2)"));
    assert!(shape_lines(&ui).contains(&"~ rect .tag [65 0 20x20]".to_string()), "{:?}", shape_lines(&ui));
    ui.set_time(1.5);
    ui.update(120.0, 40.0);
    ui.update(120.0, 40.0);
    assert!(!ui.is_animating(), "the stamp is over");
    assert!(shape_lines(&ui).contains(&"~ rect .tag [70 5 10x10]".to_string()));
    // the pupil looks left
    let host = ui.find("host").unwrap();
    ui.set(host, "class", "left").unwrap();
    ui.set_time(2.0);
    ui.update(120.0, 40.0);
    ui.set_time(2.5);
    ui.update(120.0, 40.0);
    assert!(shape_lines(&ui).contains(&"~ rect .pupil [35 0 10x10]".to_string()), "{:?}", shape_lines(&ui));
    ui.set_time(3.5);
    ui.update(120.0, 40.0);
    ui.update(120.0, 40.0);
    assert!(shape_lines(&ui).contains(&"~ rect .pupil [30 0 10x10]".to_string()));
    assert!(!ui.is_animating());
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// The box `[x, y, w, h]` of the `~` line with `key` (a class).
fn shape_box(ui: &Ui, key: &str) -> [f32; 4] {
    let lines = shape_lines(ui);
    let line = lines.iter().find(|l| l.split_whitespace().any(|w| w == key)).unwrap_or_else(|| panic!("no {key} in {lines:?}"));
    let inner = &line[line.find('[').unwrap() + 1..line.find(']').unwrap()];
    let v: Vec<f32> = inner.split([' ', 'x']).filter_map(|v| v.parse().ok()).collect();
    [v[0], v[1], v[2], v[3]]
}

/// The box of a `text` in the dump is the one of its glyphs as drawn (the
/// same layout): the advance placed by `text-anchor`, from the font's
/// ascent to its descent. The ink of the drawn glyphs is inside it and
/// spans nearly all its width. `letter-spacing` and `font-weight` from a
/// page rule widen it.
#[test]
fn the_box_of_a_text_is_where_its_glyphs_are_drawn() {
    let css = ".w .wide { letter-spacing: 2px } .w .bold { font-weight: 700 }";
    let body = r##"<svg class="w" viewBox="0 0 100 60" width="200" height="120"><text class="mid" x="50" y="15" text-anchor="middle" font-size="12">BETA</text><text class="start" x="10" y="35" font-size="12">BETA</text><text class="end" x="90" y="55" text-anchor="end" font-size="12">BETA</text></svg><svg class="w" viewBox="0 0 100 60" width="200" height="120"><text class="wide" x="10" y="15" font-size="12">BETA</text><text class="bold" x="10" y="35" font-size="12">BETA</text></svg>"##;
    let mut ui = page(css, body, 220.0, 260.0);
    let (mid, start, end) = (shape_box(&ui, ".mid"), shape_box(&ui, ".start"), shape_box(&ui, ".end"));
    assert!((mid[0] + mid[2] / 2.0 - 100.0).abs() < 0.05, "middle: {mid:?}");
    assert!((start[0] - 20.0).abs() < 0.05, "start: {start:?}");
    assert!((end[0] + end[2] - 180.0).abs() < 0.05, "end: {end:?}");
    assert_eq!((mid[2], mid[3]), (start[2], start[3]), "the same text, the same size");
    assert!(mid[2] > 50.0 && mid[2] < 75.0, "about 2.6 em of 24 px: {mid:?}");
    // from the ascent to the descent, whole pixels (Noto Sans: 1.069 and
    // 0.293 em of 24 px: 26 and 7)
    assert_eq!((mid[1], mid[3]), (30.0 - 26.0, 33.0));
    // the ink of each text is inside its box and spans it
    let s = ui.render(220, 260, 1.0);
    for b in [mid, start, end] {
        let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
        for y in 0..130 {
            for x in 0..220 {
                let near = (y as f32) >= b[1] - 4.0 && (y as f32) <= b[1] + b[3] + 4.0 && (x as f32) >= b[0] - 10.0 && (x as f32) <= b[0] + b[2] + 10.0;
                if near && s.pixel(x, y) & 0xff < 128 {
                    (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                }
            }
        }
        assert!(x0 as f32 >= b[0] - 0.5 && x1 as f32 <= b[0] + b[2] + 0.5, "ink {x0}..{x1} in {b:?}");
        assert!(y0 as f32 >= b[1] && y1 as f32 <= b[1] + b[3], "ink {y0}..{y1} in {b:?}");
        assert!(x0 as f32 - b[0] < 4.0 && b[0] + b[2] - x1 as f32 <= 4.0, "ink {x0}..{x1} spans {b:?}");
    }
    let (wide, bold) = (shape_box(&ui, ".wide"), shape_box(&ui, ".bold"));
    // 2 user units after each of the 4 letters, 2 px each
    assert!((wide[2] - start[2] - 16.0).abs() < 0.05, "{wide:?} {start:?}");
    assert!(bold[2] > start[2] + 1.0, "{bold:?} {start:?}");
}
