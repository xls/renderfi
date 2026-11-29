//! The single transform properties `translate`, `rotate` and `scale`
//! (CSS Transforms 2): painting, hit testing, the order with `transform`,
//! transitions and animations of each by itself, and 3D.

use crate::Ui;
use rf_core::NodeId;
use rf_core::style::{Single, TransformFn};
use rf_render::{Cmd, Rect};

/// A black 200 x 200 page with a red bar 100 x 20 at (50, 90) that has a
/// green 10 x 20 tip at its left end.
fn page(css: &str) -> (Ui, NodeId, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui
        .load_markup(r#"<box id="root" style="width: 200; height: 200; background-color: #000000"><box id="bar" style="position: absolute; left: 50; top: 90; width: 100; height: 20; background-color: #ff0000"><box id="tip" style="width: 10; height: 20; background-color: #00ff00"/></box></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    let (bar, tip) = (ui.find("bar").unwrap(), ui.find("tip").unwrap());
    (ui, root, bar, tip)
}

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLACK: u32 = 0xFF00_0000;

#[test]
fn rotate_translate_and_scale_paint_and_hit_but_keep_the_layout() {
    let (mut ui, root, bar, tip) = page("");
    // turned a quarter around its center (100, 100): x 90..110, y 50..150
    ui.set(bar, "rotate", "90deg").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert!(!ui.stats().relayout, "paint only");
    assert_eq!(ui.layout(bar).unwrap().rect, Rect::new(50.0, 90.0, 100.0, 20.0), "the layout box stays");
    assert_eq!((s.pixel(100, 140), s.pixel(60, 100), s.pixel(100, 55)), (RED, BLACK, GREEN));
    assert_eq!((ui.hit_test(100.0, 140.0), ui.hit_test(100.0, 55.0), ui.hit_test(60.0, 100.0)), (Some(bar), Some(tip), Some(root)));

    // translate moves along the page's axes, before the turn: 30 px right
    ui.set(bar, "translate", "30px").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(130, 140), s.pixel(100, 140)), (RED, BLACK));
    assert_eq!(ui.hit_test(130.0, 55.0), Some(tip));

    // `transform` comes after the three: its translate is in the turned
    // axes, so translateX goes down the page
    ui.set(bar, "transform", "translateX(20px)").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(130, 160), s.pixel(130, 72), s.pixel(130, 55)), (RED, GREEN, BLACK));

    // scale: around the origin, after rotate
    for p in ["translate", "rotate", "transform"] {
        ui.set(bar, p, "none").unwrap();
    }
    ui.set(bar, "scale", "0.5 1").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(76, 100), s.pixel(74, 100), s.pixel(126, 100)), (GREEN, BLACK, BLACK));
    assert_eq!(ui.hit_test(77.0, 100.0), Some(tip));
    // `transform-origin` counts for them too
    ui.set(bar, "transform-origin", "left top").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!((s.pixel(52, 100), s.pixel(98, 100), s.pixel(101, 100)), (GREEN, RED, BLACK));

    // none of them: the node has no transform at all
    ui.set(bar, "scale", "none").unwrap();
    ui.update(200.0, 200.0);
    assert!(ui.layout(bar).unwrap().style.paint.transform.is_none());
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn the_three_compose_as_one_transform_list() {
    // translate, rotate, scale, then transform: the same matrix as the
    // functions in that order, around the same origin
    let (mut ui, _, bar, _) = page("#bar { translate: 10px 20%; rotate: 30deg; scale: 1.5 0.5; transform: skewX(10deg) translate(4px, 2px); transform-origin: 20% 70% }");
    let l = ui.layout(bar).unwrap();
    let t = l.style.paint.transform.as_ref().expect("a transform");
    let rect = [l.rect.x, l.rect.y, l.rect.width, l.rect.height];
    let list = rf_core::style::TransformList::parse("translate(10px, 20%) rotate(30deg) scale(1.5, 0.5) skewX(10deg) translate(4px, 2px)").unwrap();
    let (got, want) = (t.matrix(rect), list.matrix(&t.origin, rect));
    assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3), "{got:?} != {want:?}");
    // the hit test follows the same matrix
    let screen = |x: f32, y: f32| (want[0] * x + want[2] * y + want[4], want[1] * x + want[3] * y + want[5]);
    let (cx, cy) = screen(l.rect.x + 50.0, l.rect.y + 10.0);
    assert_eq!(ui.hit_test(cx, cy), Some(bar));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn each_one_transitions_by_itself() {
    let css = "#bar { transition: translate 100ms linear, rotate 100ms linear, scale 100ms linear }
               #bar.on { translate: 40px 10px; rotate: 90deg; scale: 2 }";
    let (mut ui, _, bar, _) = page(css);
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(200.0, 200.0);
    };
    ui.set(bar, "class", "on").unwrap();
    at(&mut ui, 0.0);
    at(&mut ui, 0.05);
    let paint = &ui.layout(bar).unwrap().style.paint;
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    assert!(matches!(paint.single_transform(Single::Translate), TransformFn::Translate { x, y, .. } if near(x, 20.0) && near(y, 5.0)), "{:?}", paint.single_transform(Single::Translate));
    assert!(matches!(paint.single_transform(Single::Rotate), TransformFn::Rotate(d) if near(d, 45.0)), "{:?}", paint.single_transform(Single::Rotate));
    assert!(matches!(paint.single_transform(Single::Scale), TransformFn::Scale(x, y) if near(x, 1.5) && near(y, 1.5)));
    assert!(paint.transform_list().is_none(), "the transform list is not touched");
    assert!(ui.layout(bar).unwrap().transform_animating, "a moving transform");
    assert!(!ui.stats().relayout, "no layout while it moves");
    at(&mut ui, 0.2);
    let paint = &ui.layout(bar).unwrap().style.paint;
    assert_eq!(paint.single_transform(Single::Rotate), TransformFn::Rotate(90.0));
    // and back to none
    ui.set(bar, "class", "").unwrap();
    at(&mut ui, 0.25);
    at(&mut ui, 0.30);
    let r = ui.layout(bar).unwrap().style.paint.single_transform(Single::Rotate);
    assert!(matches!(r, TransformFn::Rotate(d) if near(d, 45.0)), "{r:?}");
    at(&mut ui, 0.5);
    assert!(ui.layout(bar).unwrap().style.paint.transform.is_none(), "all none again: no transform");
}

#[test]
fn turns_around_two_axes_blend_and_keyframes_animate_them() {
    let css = "@keyframes spin { from { rotate: 0deg } to { rotate: 1turn } }
               @keyframes hop { 50% { translate: 0 -20px } }
               #bar { animation: spin 100ms linear, hop 100ms linear }
               #tip { transition: rotate 100ms linear }
               #tip.on { rotate: y 90deg }";
    let (mut ui, _, bar, tip) = page(css);
    ui.set_time(0.025);
    ui.update(200.0, 200.0);
    let p = &ui.layout(bar).unwrap().style.paint;
    assert!(matches!(p.single_transform(Single::Rotate), TransformFn::Rotate(d) if (d - 90.0).abs() < 1e-2), "{:?}", p.single_transform(Single::Rotate));
    assert!(matches!(p.single_transform(Single::Translate), TransformFn::Translate { y, .. } if (y + 10.0).abs() < 1e-2), "{:?}", p.single_transform(Single::Translate));
    // from a turn around z (none) to one around y: half way is a 3D turn
    ui.set(tip, "class", "on").unwrap();
    ui.update(200.0, 200.0);
    ui.set_time(0.075);
    ui.update(200.0, 200.0);
    let r = ui.layout(tip).unwrap().style.paint.single_transform(Single::Rotate);
    assert!(matches!(r, TransformFn::Rotate3d { y, degrees, .. } if y > 0.0 && (degrees - 45.0).abs() < 1e-2), "{r:?}");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn rotate_around_y_under_a_perspective_is_drawn_in_3d() {
    let (mut ui, root, bar, _) = page("#root { perspective: 400px } #bar { rotate: y 60deg }");
    let list = ui.display_list().clone();
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::PushTransform3d { .. })), "a 3D transform");
    // turned 60 degrees around y: half as wide on screen, around its center
    let s = ui.render(200, 200, 1.0);
    assert_eq!(s.pixel(100, 100), RED);
    assert_eq!(s.pixel(55, 100), BLACK, "the left end comes closer to the middle");
    assert_eq!(ui.hit_test(55.0, 100.0), Some(root));
    assert_eq!(ui.hit_test(100.0, 100.0), Some(bar));
    // a translate along z moves it towards the eye: larger
    ui.set(bar, "rotate", "none").unwrap();
    ui.set(bar, "translate", "0 0 100px").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!(s.pixel(40, 100), GREEN, "nearer: wider than its box (x 50..150)");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn a_value_that_cannot_be_read_warns_and_counts_as_none() {
    let (mut ui, _, bar, _) = page("#bar { rotate: sideways; scale: 2 }");
    let p = &ui.layout(bar).unwrap().style.paint;
    assert_eq!((p.single_transform(Single::Rotate), p.single_transform(Single::Scale)), (TransformFn::None, TransformFn::Scale(2.0, 2.0)));
    assert!(ui.take_warnings().iter().any(|w| w.starts_with("rotate: 'sideways'")));
}
