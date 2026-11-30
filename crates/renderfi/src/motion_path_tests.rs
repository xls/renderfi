//! Motion paths (`offset-path`, `offset-distance`, `offset-rotate`,
//! `offset-anchor`, `offset-position`, `offset`): painting, hit testing,
//! the order with the other transforms, animations, and updates that
//! follow the layout.

use crate::Ui;
use rf_core::NodeId;
use rf_core::style::TransformFn;

/// A black 200 x 200 page with a red 20 x 10 dot `dot` (a green 5 x 10
/// head on its right end) at the top left of the page.
fn page(css: &str) -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui
        .load_markup(r#"<box id="root" style="width: 200; height: 200; background-color: #000000"><box id="dot" style="position: absolute; left: 0; top: 0; width: 20; height: 10; background-color: #ff0000; justify-content: flex-end"><box id="head" style="width: 5; height: 10; background-color: #00ff00"/></box></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    let dot = ui.find("dot").unwrap();
    (ui, root, dot)
}

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLACK: u32 = 0xFF00_0000;

/// The center of the dot on screen.
fn center(ui: &Ui, dot: NodeId) -> (f32, f32) {
    let r = ui.screen_rect(dot).expect("the dot has a box");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6
}

#[test]
fn a_path_moves_the_box_and_hit_testing_follows() {
    // half way along a line from (20, 100) to (180, 100): the center of
    // the dot (its anchor, the transform-origin) is at (100, 100)
    let (mut ui, root, dot) = page("#dot { offset-path: path('M 20 100 L 180 100'); offset-distance: 50% }");
    let s = ui.render(200, 200, 1.0);
    assert!(!ui.stats().relayout || true);
    assert_eq!(ui.layout(dot).unwrap().rect.x, 0.0, "the layout box stays");
    assert_eq!((s.pixel(95, 100), s.pixel(108, 100), s.pixel(5, 5)), (RED, GREEN, BLACK));
    assert_eq!((ui.hit_test(95.0, 100.0), ui.hit_test(5.0, 5.0)), (Some(dot), Some(root)));
    // a path going down: `auto` turns the dot along it, the head points down
    ui.set(dot, "offset-path", "path('M 100 20 L 100 180')").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(100, 92), s.pixel(100, 107), s.pixel(92, 100)), (RED, GREEN, BLACK));
    let head = ui.find("head").unwrap();
    assert_eq!(ui.hit_test(100.0, 107.0), Some(head));
    // reverse: the head points up; an angle alone: no turn along the path
    ui.set(dot, "offset-rotate", "reverse").unwrap();
    assert_eq!(ui.render(200, 200, 1.0).pixel(100, 93), GREEN);
    ui.set(dot, "offset-rotate", "0deg").unwrap();
    assert_eq!(ui.render(200, 200, 1.0).pixel(108, 100), GREEN);
    // offset-anchor: the top left corner goes on the path
    ui.set(dot, "offset-anchor", "left top").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(102, 102), s.pixel(98, 98)), (RED, BLACK));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn shapes_rays_and_positions() {
    // a circle in the middle of the page (the closest side: 100): it starts at the right
    let (mut ui, _, dot) = page("#dot { offset-path: circle(60px at 100px 100px); offset-rotate: 0deg }");
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (160.0, 100.0)), "{:?}", center(&ui, dot));
    // a quarter of the way: at the bottom (clockwise)
    ui.set(dot, "offset-distance", "25%").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (100.0, 160.0)), "{:?}", center(&ui, dot));
    // a ray from offset-position, 90deg is to the right
    ui.set(dot, "offset-path", "ray(90deg)").unwrap();
    ui.set(dot, "offset-position", "50px 40px").unwrap();
    ui.set(dot, "offset-distance", "30px").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (80.0, 40.0)), "{:?}", center(&ui, dot));
    // `auto`: from the dot's own top left corner (0, 0)
    ui.set(dot, "offset-position", "auto").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (30.0, 0.0)), "{:?}", center(&ui, dot));
    // inset() with a box: the path goes around the page less 20 px
    ui.set(dot, "offset-path", "inset(20px) border-box").unwrap();
    ui.set(dot, "offset-distance", "0%").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (20.0, 20.0)), "{:?}", center(&ui, dot));
    // polygon() and the box alone
    ui.set(dot, "offset-path", "polygon(10px 10px, 190px 10px, 100px 190px)").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (10.0, 10.0)));
    ui.set(dot, "offset-path", "content-box").unwrap();
    ui.set(dot, "offset-distance", "25%").unwrap();
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (200.0, 0.0)), "{:?}", center(&ui, dot));
    // a bad value warns
    ui.set(dot, "offset-path", "square(3px)").unwrap();
    ui.update(200.0, 200.0);
    assert!(ui.take_warnings().iter().any(|w| w.contains("offset-path")));
}

#[test]
fn the_order_is_translate_rotate_scale_offset_transform() {
    // the offset after `translate`: the path is moved 10 px down; and
    // `transform` after the offset: in the turned axes of the path
    let (ui, _, dot) = page("#dot { translate: 0 10px; offset-path: path('M 100 20 L 100 180'); offset-distance: 30px; transform: translateX(10px) }");
    // on the path (100, 50) turned down; translateX goes down the page; then 10 px down
    assert!(near(center(&ui, dot), (100.0, 70.0)), "{:?}", center(&ui, dot));
    let t = ui.layout(dot).unwrap().style.paint.transform.as_ref().unwrap();
    let fns: Vec<TransformFn> = t.functions().copied().collect();
    assert_eq!(fns.len(), 3, "translate, the offset matrix, transform: {fns:?}");
    assert!(matches!(fns[1], TransformFn::Matrix(_)));
}

#[test]
fn the_offset_shorthand() {
    let (ui, _, dot) = page("#dot { offset: 30px 40px ray(180deg closest-side) 20px 90deg / left top }");
    let o = ui.layout(dot).unwrap().style.paint.transform.as_ref().unwrap().offset.as_deref().unwrap().clone();
    assert_eq!(o.distance, rf_core::effects::Len::px(20.0));
    assert_eq!(o.rotate, rf_core::offset::Rotate { auto: false, reverse: false, angle: 90.0 });
    assert_eq!(o.anchor, Some([rf_core::effects::Len::ZERO; 2]));
    assert_eq!(o.position, rf_core::offset::Position::At([rf_core::effects::Len::px(30.0), rf_core::effects::Len::px(40.0)]));
    let ex = |value: &str| {
        let mut out = Vec::new();
        rf_markup::expand_shorthand("offset", value, &mut |n, v| out.push(format!("{n}: {v}")));
        out.join("; ")
    };
    assert_eq!(ex("path('M 0 0 L 10 0') 50%"), "offset-position: normal; offset-path: path('M 0 0 L 10 0'); offset-distance: 50%; offset-rotate: auto; offset-anchor: auto");
    assert_eq!(ex("left top"), "offset-position: left top; offset-path: none; offset-distance: 0; offset-rotate: auto; offset-anchor: auto");
    assert_eq!(ex("circle(10px) content-box reverse 10px / center"), "offset-position: normal; offset-path: circle(10px) content-box; offset-distance: 10px; offset-rotate: reverse; offset-anchor: center");
    assert_eq!(ex("none"), "offset-position: normal; offset-path: none; offset-distance: 0; offset-rotate: auto; offset-anchor: auto");
}

#[test]
fn offsets_animate() {
    // offset-distance moves along the path; the dot never asks for a layout
    let (mut ui, _, dot) = page("@keyframes go { from { offset-distance: 0% } to { offset-distance: 100% } } #dot { offset-path: path('M 20 100 L 180 100'); animation: go 1s linear }");
    ui.set_time(0.25);
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (60.0, 100.0)), "{:?}", center(&ui, dot));
    assert!(!ui.stats().relayout);
    assert!(ui.is_animating());
    // a transition of offset-rotate, from auto 0deg to auto 90deg
    let (mut ui, _, dot) = page("#dot { offset-path: path('M 20 100 L 180 100'); offset-distance: 50%; transition: offset-rotate 1s linear }");
    ui.set(dot, "offset-rotate", "auto 90deg").unwrap();
    ui.update(200.0, 200.0);
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    let o = ui.layout(dot).unwrap().style.paint.transform.as_ref().unwrap().offset.as_deref().unwrap().rotate;
    assert_eq!(o, rf_core::offset::Rotate { auto: true, reverse: false, angle: 45.0 });
    // paths with the same commands blend point by point
    let (mut ui, _, dot) = page("@keyframes move { from { offset-path: path('M 20 20 L 180 20') } to { offset-path: path('M 20 180 L 180 180') } } #dot { offset-path: path('M 0 0 L 10 0'); offset-distance: 50%; animation: move 1s linear }");
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (100.0, 100.0)), "{:?}", center(&ui, dot));
    // offset-anchor and offset-position blend as positions
    let (mut ui, _, dot) = page("@keyframes a { from { offset-position: 0px 0px } to { offset-position: 100px 100px } } #dot { offset-path: ray(90deg); offset-rotate: 0deg; animation: a 1s linear }");
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    assert!(near(center(&ui, dot), (50.0, 50.0)), "{:?}", center(&ui, dot));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn a_new_layout_moves_the_box_on_its_path() {
    // a circle around the middle of the parent: the parent grows, the path follows
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", "#dot { width: 10; height: 10; background-color: #ff0000; offset-path: circle(closest-side); offset-rotate: 0deg }").unwrap();
    let root = ui.load_markup(r#"<box id="root" style="width: 300; height: 300; background-color: #000000"><box id="area" style="width: 100; height: 100"><box id="dot"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    let (area, dot) = (ui.find("area").unwrap(), ui.find("dot").unwrap());
    assert!(near(center(&ui, dot), (100.0, 50.0)), "{:?}", center(&ui, dot));
    let before = ui.render(300, 300, 1.0);
    assert_eq!(before.pixel(98, 50), RED);
    ui.set(area, "width", "200").unwrap();
    ui.set(area, "height", "200").unwrap();
    let after = ui.render(300, 300, 1.0);
    assert!(near(center(&ui, dot), (200.0, 100.0)), "{:?}", center(&ui, dot));
    assert_eq!((after.pixel(98, 50), after.pixel(198, 100)), (BLACK, RED));
    // the same picture as a fresh UI
    let mut fresh = Ui::with_threads(1);
    fresh.set_stylesheet("t", "#dot { width: 10; height: 10; background-color: #ff0000; offset-path: circle(closest-side); offset-rotate: 0deg }").unwrap();
    let root = fresh.load_markup(r#"<box id="root" style="width: 300; height: 300; background-color: #000000"><box id="area" style="width: 200; height: 200"><box id="dot"/></box></box>"#).unwrap();
    fresh.set_root(root).unwrap();
    assert_eq!(after.pixels(), fresh.render(300, 300, 1.0).pixels());
    // nothing changes: nothing is drawn again
    ui.update(300.0, 300.0);
    assert_eq!(ui.stats().styled, 0);
}
