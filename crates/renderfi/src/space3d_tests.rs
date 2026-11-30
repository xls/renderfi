//! CSS 3D transforms on the UI side (space3d.rs): what the display list
//! holds, the order of `preserve-3d` children, hit testing through a
//! perspective, `node_to_screen`, and how 3D transforms animate.

use crate::Ui;
use rf_core::NodeId;
use rf_core::style::TransformFn;
use rf_render::effect::{self as fx, Homography};
use rf_render::{Cmd, DisplayList, Fill, Matrix3d};

/// A UI with `markup` as the root, laid out in a 400 x 300 window.
fn ui_with(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    ui
}

fn frame(ui: &mut Ui) -> DisplayList {
    ui.update(400.0, 300.0);
    ui.display_list().clone()
}

/// The 3D pushes of a list: (matrix, flatten, backface_hidden, animating).
fn pushes(list: &DisplayList) -> Vec<(Matrix3d, bool, bool, bool)> {
    list.cmds.iter().filter_map(|c| if let Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, .. } = c { Some((*matrix, *flatten, *backface_hidden, *animating)) } else { None }).collect()
}

/// The solid colours of the rectangles of a list, in paint order.
fn colors(list: &DisplayList) -> Vec<u32> {
    list.cmds.iter().filter_map(|c| if let Cmd::Rect { fill: Fill::Solid(c), .. } = c { Some(*c) } else { None }).collect()
}

fn near(a: (f32, f32), b: (f32, f32), by: f32) -> bool {
    (a.0 - b.0).abs() <= by && (a.1 - b.1).abs() <= by
}

/// A scene that fills the window, with a 200 x 100 card in its middle
/// (at 100, 100). `css` styles `.scene` and `.card`.
const SCENE: &str = r#"<box id="scene" class="scene" style="width: 400; height: 300; background-color: #ffffff; align-items: center; justify-content: center">
       <box id="card" class="card" style="width: 200; height: 100; background-color: #ff0000; align-items: flex-start">
         <box id="button" style="width: 40; height: 20; background-color: #0000ff"/>
       </box>
     </box>"#;

#[test]
fn a_2d_transform_is_drawn_as_before() {
    for (css, pushed) in [("rotate(30deg)", true), ("skewX(20deg)", true), ("matrix(1, 0.2, 0, 1, 4, 0)", true), ("scale(2) rotateZ(10deg)", true), ("translate(10px, 5px)", false)] {
        let mut ui = ui_with(&format!(".card {{ transform: {css} }}"), SCENE);
        let list = frame(&mut ui);
        assert!(pushes(&list).is_empty(), "{css}: no 3D push");
        assert_eq!(list.cmds.iter().filter(|c| matches!(c, Cmd::PushTransform { .. })).count(), pushed as usize, "{css}");
    }
    // the skew is in the matrix: the bottom edge is moved right
    let ui = ui_with(".card { transform: skewX(45deg); transform-origin: top left }", SCENE);
    let card = ui.find("card").unwrap();
    let m = ui.node_to_screen(card).unwrap();
    assert!(near(rf_render::map_point(&m, 100.0, 200.0), (200.0, 200.0), 1e-3));
    assert_eq!(ui.hit_test(250.0, 190.0), ui.find("card"), "inside the leaning box");
    assert_eq!(ui.hit_test(110.0, 190.0), ui.find("scene"), "where the box was");
}

#[test]
fn a_3d_transform_is_a_3d_push_with_the_parents_perspective() {
    let mut ui = ui_with(".scene { perspective: 400px } .card { transform: rotateY(60deg) }", SCENE);
    let list = frame(&mut ui);
    let found = pushes(&list);
    assert_eq!(found.len(), 1);
    let (matrix, flatten, backface_hidden, animating) = found[0];
    assert!(flatten && !backface_hidden && !animating);
    assert!(!list.cmds.iter().any(|c| matches!(c, Cmd::PushTransform { .. })));
    // the middle of the card stays; the right edge is away from the eye, so
    // it is shorter than the left edge, and both are nearer to the middle
    let h = fx::homography(&matrix);
    let at = |x: f32, y: f32| fx::map_point3d(&h, x, y).unwrap();
    assert!(near(at(200.0, 150.0), (200.0, 150.0), 1e-3));
    let (left, right) = (at(100.0, 200.0).1 - at(100.0, 100.0).1, at(300.0, 200.0).1 - at(300.0, 100.0).1);
    assert!(right < 100.0 && left > 100.0 && at(300.0, 150.0).0 < 250.0 && at(100.0, 150.0).0 > 100.0, "left {left}, right {right}");
    // the numbers: x' = 200 + 100 cos 60 / (1 + 100 sin 60 / 400)
    let w = 1.0 + 100.0 * 60.0f32.to_radians().sin() / 400.0;
    assert!(near(at(300.0, 150.0), (200.0 + 50.0 / w, 150.0), 1e-2), "{:?}", at(300.0, 150.0));
    assert!(near(at(300.0, 100.0), (200.0 + 50.0 / w, 150.0 - 50.0 / w), 1e-2));

    // `perspective-origin` moves the eye: the point in front of it stays
    let mut ui = ui_with(".scene { perspective: 400px; perspective-origin: left top } .card { transform: translateZ(200px) }", SCENE);
    let h = fx::homography(&pushes(&frame(&mut ui))[0].0);
    assert!(near(fx::map_point3d(&h, 100.0, 100.0).unwrap(), (200.0, 200.0), 1e-2), "twice as far from the corner");

    // without a perspective the turn only makes the card narrower
    let mut ui = ui_with(".card { transform: rotateY(60deg) }", SCENE);
    let (matrix, ..) = pushes(&frame(&mut ui))[0];
    assert!(near(fx::map_point3d(&fx::homography(&matrix), 300.0, 100.0).unwrap(), (250.0, 100.0), 1e-3));
    // perspective() in the list does the same as the property for one node
    let mut ui = ui_with(".card { transform: perspective(400px) rotateY(60deg) }", SCENE);
    let h = fx::homography(&pushes(&frame(&mut ui))[0].0);
    assert!(near(fx::map_point3d(&h, 300.0, 150.0).unwrap(), (200.0 + 50.0 / w, 150.0), 1e-2));
    // a parent's perspective does nothing to a child that stays in the plane
    let mut ui = ui_with(".scene { perspective: 400px } .card { transform: rotate(10deg) }", SCENE);
    let list = frame(&mut ui);
    assert!(pushes(&list).is_empty() && list.cmds.iter().any(|c| matches!(c, Cmd::PushTransform { .. })));
}

const CUBE: &str = r#"<box id="scene" class="scene" style="width: 400; height: 300; background-color: #ffffff; align-items: center; justify-content: center">
       <box id="cube" class="cube" style="width: 100; height: 100">
         <box id="front" class="front" style="position: absolute; left: 0; top: 0; width: 100; height: 100; background-color: #ff0000"/>
         <box id="back" class="back" style="position: absolute; left: 0; top: 0; width: 100; height: 100; background-color: #0000ff"/>
         <box id="flat" style="position: absolute; left: 0; top: 0; width: 10; height: 10; background-color: #00ff00"/>
       </box>
     </box>"#;

const CUBE_CSS: &str = ".scene { perspective: 600px } .cube { transform-style: preserve-3d } .front { transform: translateZ(50px) } .back { transform: translateZ(-50px) }";

#[test]
fn preserve_3d_children_share_the_space_and_are_painted_back_to_front() {
    let (red, blue, green) = (0xFFFF_0000, 0xFF00_00FF, 0xFF00_FF00);
    // the back face is later in the tree, but it is painted first; the
    // child without a transform is in the cube's plane, between them
    let mut ui = ui_with(&format!("{CUBE_CSS} .cube {{ transform: rotateY(20deg) }}"), CUBE);
    let list = frame(&mut ui);
    assert_eq!(colors(&list)[1..], [blue, green, red]);
    let found = pushes(&list);
    assert_eq!(found.iter().map(|p| p.1).collect::<Vec<_>>(), [true, false, false], "the cube is flattened into the scene, its faces are not flattened into it");
    // the children's pushes are directly inside the cube's
    let at = list.cmds.iter().position(|c| matches!(c, Cmd::PushTransform3d { flatten: true, .. })).unwrap();
    assert!(matches!(list.cmds[at + 1], Cmd::PushTransform3d { flatten: false, .. }), "{:?}", &list.cmds[at..at + 2]);
    // the front face is nearer: it is larger on screen than the back face
    let size = |ui: &Ui, id: &str| ui.screen_rect(ui.find(id).unwrap()).unwrap().height;
    assert!(size(&ui, "front") > 100.0 && size(&ui, "back") < 100.0, "{} {}", size(&ui, "front"), size(&ui, "back"));
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("front"), "the face in front takes the click");

    // turned around, the back face is in front
    let mut ui = ui_with(&format!("{CUBE_CSS} .cube {{ transform: rotateY(200deg) }}"), CUBE);
    assert_eq!(colors(&frame(&mut ui))[1..], [red, green, blue]);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("back"));
    assert!(size(&ui, "back") > 100.0 && size(&ui, "front") < 100.0);

    // the cube's matrix and the face's matrix are multiplied in space: a
    // face moved towards the eye and a cube turned by a quarter puts the
    // face to the side, seen from its edge (flat, it would stay in place)
    let ui = ui_with(".cube { transform-style: preserve-3d; transform: rotateY(90deg) } .front { transform: translateZ(50px) }", CUBE);
    let r = ui.screen_rect(ui.find("front").unwrap()).unwrap();
    assert!(r.width < 0.01 && (r.x - 250.0).abs() < 0.01, "{r:?}");
    let ui = ui_with(".cube { transform: rotateY(90deg) } .front { transform: translateZ(50px) }", CUBE);
    let r = ui.screen_rect(ui.find("front").unwrap()).unwrap();
    assert!(r.width < 0.01 && (r.x - 200.0).abs() < 0.01, "flat: {r:?}");

    // what makes the cube flat: the children are flattened, in tree order
    for flat in ["overflow: hidden", "opacity: 0.5", "filter: blur(1px)", "clip-path: circle(60px)", "transform-style: flat"] {
        let mut ui = ui_with(&format!("{CUBE_CSS} .cube {{ transform: rotateY(20deg); {flat} }}"), CUBE);
        let list = frame(&mut ui);
        let inner: Vec<bool> = list.cmds.iter().flat_map(|c| if let Cmd::List { list, .. } = c { pushes(list) } else { Vec::new() }).chain(pushes(&list)).map(|p| p.1).collect();
        assert!(inner.len() == 3 && inner.iter().all(|flatten| *flatten), "{flat}: {inner:?}");
        assert_eq!(ui.hit_test(200.0, 150.0), ui.find("back"), "{flat}: the last child is on top");
    }
    // `will-change` is a hint: the space stays (as in browsers)
    let mut ui = ui_with(&format!("{CUBE_CSS} .cube {{ transform: rotateY(20deg); will-change: transform }}"), CUBE);
    let list = frame(&mut ui);
    assert_eq!(colors(&list)[1..], [blue, green, red]);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("front"), "will-change: the face in front takes the click");
}

#[test]
fn a_hidden_back_face_is_not_drawn_and_not_hit() {
    let css = ".scene { perspective: 600px } .card { backface-visibility: hidden; transition: transform 100ms linear } .card.turned { transform: rotateY(180deg) }";
    let mut ui = ui_with(css, SCENE);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("card"));
    assert!(pushes(&frame(&mut ui)).is_empty(), "no transform, no push");
    let card = ui.find("card").unwrap();
    ui.set(card, "class", "card turned").unwrap();
    ui.set_time(1.0);
    ui.update(400.0, 300.0);
    // a third of the way: 60 degrees, the front still shows
    ui.set_time(1.0 + 0.1 / 3.0);
    let list = frame(&mut ui);
    assert_eq!(pushes(&list).iter().map(|p| (p.2, p.3)).collect::<Vec<_>>(), [(true, true)], "hidden back, and animating");
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("card"));
    assert_eq!(ui.render(400, 300, 1.0).pixel(200, 150), 0xFFFF_0000);
    // two thirds: 120 degrees, the back would show
    ui.set_time(1.0 + 0.2 / 3.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("scene"), "the back is hidden: the click goes through");
    assert_eq!(ui.render(400, 300, 1.0).pixel(200, 150), 0xFFFF_FFFF, "and nothing of the card is drawn");
    // without the property the back shows, mirrored: the button is on the right
    let ui = ui_with(".scene { perspective: 600px } .card { transform: rotateY(180deg) }", SCENE);
    assert_eq!(ui.hit_test(295.0, 105.0), ui.find("button"));
    assert_eq!(ui.hit_test(105.0, 105.0), ui.find("card"));
    // a mirror in the plane shows the back too
    let mut ui = ui_with(".card { backface-visibility: hidden; transform: scaleX(-1) }", SCENE);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("scene"));
    assert!(pushes(&frame(&mut ui))[0].2);
}

#[test]
fn hit_tests_and_node_to_screen_go_through_the_perspective() {
    let mut ui = ui_with(".scene { perspective: 400px } .card { transform: rotateY(60deg) }", SCENE);
    let (scene, card, button) = (ui.find("scene"), ui.find("card").unwrap(), ui.find("button").unwrap());
    let h: Homography = ui.node_to_screen_3d(card).unwrap();
    assert_eq!(h, fx::homography(&pushes(&frame(&mut ui))[0].0));
    let on_screen = |x: f32, y: f32| fx::map_point3d(&h, x, y).unwrap();
    // points of the card: near its left (near) edge and its right (far) edge
    for (x, y) in [(105.0, 105.0), (105.0, 195.0), (295.0, 105.0), (295.0, 195.0), (200.0, 150.0)] {
        let (sx, sy) = on_screen(x, y);
        let hit = ui.hit_test(sx, sy);
        assert!(hit == Some(card) || hit == Some(button), "({x}, {y}) of the card is at ({sx}, {sy})");
        // and back again
        let back = ui.screen_point_to_node(card, sx, sy).unwrap();
        assert!(near(back, (x, y), 0.01), "{back:?}");
    }
    // the button is in the card's top left corner
    let (sx, sy) = on_screen(120.0, 110.0);
    assert_eq!(ui.hit_test(sx, sy), Some(button));
    let inside = ui.screen_point_to_node(button, sx, sy).unwrap();
    assert!(near(inside, (120.0, 110.0), 0.01), "the button's layout coordinates are the card's: {inside:?}");
    // where the card would be without the transform, and is not now
    for (x, y) in [(110.0, 150.0), (290.0, 150.0)] {
        assert_eq!(ui.hit_test(x, y), scene, "({x}, {y})");
    }
    // the far edge is shorter: just above its top corner is outside, at
    // the same height on the near edge it is inside
    let (far, near_edge) = (on_screen(298.0, 100.0), on_screen(102.0, 100.0));
    assert!(far.1 > near_edge.1 + 10.0);
    assert_eq!(ui.hit_test(far.0, far.1 - 3.0), scene);
    let hit = ui.hit_test(near_edge.0, far.1 - 3.0);
    assert!(hit == Some(card) || hit == Some(button), "{hit:?}");
    // the box on screen is the box around the four corners
    let r = ui.screen_rect(card).unwrap();
    let corners = [on_screen(100.0, 100.0), on_screen(300.0, 100.0), on_screen(100.0, 200.0), on_screen(300.0, 200.0)];
    let (x0, x1) = (corners.iter().map(|c| c.0).fold(f32::MAX, f32::min), corners.iter().map(|c| c.0).fold(f32::MIN, f32::max));
    let (y0, y1) = (corners.iter().map(|c| c.1).fold(f32::MAX, f32::min), corners.iter().map(|c| c.1).fold(f32::MIN, f32::max));
    assert!(near((r.x, r.y), (x0, y0), 0.01) && near((r.x + r.width, r.y + r.height), (x1, y1), 0.01), "{r:?}");
    // the 2D transform is the closest one around the middle of the box
    let flat = ui.node_to_screen(card).unwrap();
    assert!(near(rf_render::map_point(&flat, 200.0, 150.0), on_screen(200.0, 150.0), 0.01));
    assert!(near(rf_render::map_point(&flat, 204.0, 152.0), on_screen(204.0, 152.0), 0.1));

    // a point behind the eye hits nothing of the card: turned to its edge
    // and pulled past the eye
    let ui = ui_with(".scene { perspective: 100px } .card { transform: translateZ(150px) }", SCENE);
    assert_eq!(ui.hit_test(200.0, 150.0), ui.find("scene"));
    let card = ui.find("card").unwrap();
    assert_eq!(ui.screen_point_to_node(card, 200.0, 150.0), None);

    // a scrolled perspective parent: the eye stays with the box, the card moves
    let mut ui = ui_with(
        ".scene { perspective: 400px; overflow: scroll } .card { transform: rotateY(60deg) }",
        r#"<box id="scene" class="scene" style="width: 400; height: 300; background-color: #ffffff; flex-direction: column; align-items: center">
             <box style="height: 100; flex-shrink: 0"/>
             <box id="card" class="card" style="width: 200; height: 100; flex-shrink: 0; background-color: #ff0000"/>
             <box style="height: 400; flex-shrink: 0"/>
           </box>"#,
    );
    let (scene, card) = (ui.find("scene").unwrap(), ui.find("card").unwrap());
    let before = ui.screen_rect(card).unwrap();
    ui.set_scroll_offset(scene, 0.0, 50.0);
    ui.update(400.0, 300.0);
    let after = ui.screen_rect(card).unwrap();
    assert!(after.y < before.y - 40.0, "{before:?} {after:?}");
    // above the eye's height now: the far edge leans the other way
    let h = ui.node_to_screen_3d(card).unwrap();
    let mid = fx::map_point3d(&h, 200.0, 150.0).unwrap();
    assert!(near(mid, (200.0, 100.0), 0.01), "{mid:?}");
    assert_eq!(ui.hit_test(mid.0, mid.1), Some(card));
}

#[test]
fn transforms_in_3d_animate() {
    let css = "@keyframes flip { from { transform: rotateY(0deg) } to { transform: rotateY(180deg) } }
         @keyframes tumble { from { transform: rotateX(90deg) } to { transform: rotateY(90deg) } }
         .turn { width: 20; height: 20; transform: rotateY(0deg); transition: transform 100ms linear, transform-origin 100ms linear }
         .turn.on { transform: rotateY(180deg) translateZ(10px); transform-origin: 0 0 40px }
         .flip { width: 20; height: 20; animation: flip 100ms linear }
         .tumble { width: 20; height: 20; animation: tumble 100ms linear }
         .scene { width: 100; height: 100; perspective: 200px; perspective-origin: 0 0; transition: perspective 100ms linear, perspective-origin 100ms linear }
         .scene.far { perspective: 600px; perspective-origin: 100% 50% }
         .mixed { width: 20; height: 20; transform: translate(10px, 0); transition: transform 100ms linear }
         .mixed.on { transform: matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 30, 0, 8, 1) }";
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let mut make = |class: &str| {
        let n = ui.add(Some(root), "box", "").unwrap();
        ui.set(n, "class", class).unwrap();
        n
    };
    let (turn, flip, tumble, scene, mixed) = (make("turn"), make("flip"), make("tumble"), make("scene"), make("mixed"));
    ui.set_root(root).unwrap();
    let list = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.paint.transform_list();
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 300.0);
    };
    at(&mut ui, 0.0);
    at(&mut ui, 0.05);
    // keyframes on one axis: half a turn is a quarter turn half way
    assert_eq!(list(&ui, flip).0[0], TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 90.0 });
    assert!(ui.layout(flip).unwrap().transform_animating);
    // from one axis to another: through the matrices
    let TransformFn::Matrix3d(m) = list(&ui, tumble).0[0] else { panic!("{:?}", list(&ui, tumble)) };
    let want = rf_core::transform3d::interpolate(&rf_core::transform3d::rotate(1.0, 0.0, 0.0, 90.0), &rf_core::transform3d::rotate(0.0, 1.0, 0.0, 90.0), 0.5).unwrap();
    assert!(m.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3), "{m:?}");
    at(&mut ui, 0.2);
    assert!(list(&ui, flip).is_none() && !ui.layout(flip).unwrap().transform_animating);

    // transitions: from no transform, function by function, with the origin's z
    ui.set(turn, "class", "turn on").unwrap();
    ui.set(scene, "class", "scene far").unwrap();
    ui.set(mixed, "class", "mixed on").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    assert_eq!(list(&ui, turn).0[..2], [TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 90.0 }, TransformFn::Translate3d { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: 5.0 }]);
    let t = ui.layout(turn).unwrap();
    assert!(t.transform_animating);
    let origin = t.style.paint.transform.as_ref().unwrap().origin;
    assert!((origin.z - 20.0).abs() < 1e-3 && (origin.x_percent - 25.0).abs() < 1e-3, "from the center without z: {origin:?}");
    assert!(!ui.stats().relayout, "animating a transform never lays out");
    // the perspective blends as a length, its origin like any origin
    let s = ui.layout(scene).unwrap().style.paint.transform.clone().unwrap();
    assert!((s.perspective - 400.0).abs() < 1e-2 && (s.perspective_origin.x_percent - 50.0).abs() < 1e-3 && (s.perspective_origin.y_percent - 25.0).abs() < 1e-3, "{s:?}");
    // translate() to a matrix3d: both as matrices
    let TransformFn::Matrix3d(m) = list(&ui, mixed).0[0] else { panic!("{:?}", list(&ui, mixed)) };
    assert!((m[12] - 20.0).abs() < 1e-3 && (m[14] - 4.0).abs() < 1e-3, "{m:?}");
    at(&mut ui, 1.2);
    assert_eq!(list(&ui, turn).0[0], TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 180.0 });
    assert_eq!(ui.layout(scene).unwrap().style.paint.transform.as_ref().unwrap().perspective, 600.0);
    assert!(!ui.layout(turn).unwrap().transform_animating);
}

/// The cuts of the 3D pushes of a list, with the lists inside it.
fn cuts(list: &DisplayList) -> Vec<fx::Cut> {
    list.flatten().cmds.iter().filter_map(|c| if let Cmd::PushTransform3d { cut: Some(cut), .. } = c { Some(**cut) } else { None }).collect()
}

#[test]
fn children_that_cross_are_drawn_in_parts_and_the_nearest_is_hit() {
    let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
    // the two faces turn around the same line, one to each side: left of
    // the line the red one is nearer to the eye, right of it the blue one
    let crossing = ".scene { perspective: 600px } .cube { transform-style: preserve-3d } .front { transform: rotateY(40deg) } .back { transform: rotateY(-40deg) }";
    for tilt in ["", ".cube { transform: rotateX(30deg) }"] {
        let mut ui = ui_with(&format!("{crossing} {tilt}"), CUBE);
        let list = frame(&mut ui);
        // one face is whole; the other one is there twice, each time
        // inside a push with one line, and the two lines are opposite
        let found = cuts(&list);
        assert_eq!(found.len(), 2, "{tilt}");
        assert_eq!(found[0][0], found[1][0].map(|v| -v));
        assert!(found[0][0] != fx::NO_CUT && found.iter().all(|c| c[1..].iter().all(|l| *l == fx::NO_CUT)));
        let faces: Vec<u32> = colors(&list.flatten()).into_iter().filter(|c| *c == red || *c == blue).collect();
        assert!(faces == [red, blue, red] || faces == [blue, red, blue], "{faces:x?}");
        // a part has no transform of its own, and it is not flattened
        assert!(list.flatten().cmds.iter().all(|c| !matches!(c, Cmd::PushTransform3d { cut: Some(_), matrix, flatten, .. } if *matrix != fx::IDENTITY3D || *flatten)));
        // the picture and the pointer agree, right up to the line (x = 200)
        let picture = ui.render(400, 300, 1.0);
        for (x, color, id) in [(165, red, "front"), (196, red, "front"), (204, blue, "back"), (235, blue, "back")] {
            assert_eq!(picture.pixel(x, 150), color, "{tilt}: pixel {x}");
            assert_eq!(ui.hit_test(x as f32 + 0.5, 150.0), ui.find(id), "{tilt}: the pointer at {x}");
        }
    }
}

#[test]
fn the_order_of_a_3d_space_is_kept_while_its_planes_stay() {
    let crossing = ".scene { perspective: 600px } .cube { transform-style: preserve-3d } .front { transform: rotateY(40deg) } .back { transform: rotateY(-40deg) }";
    let mut ui = ui_with(crossing, CUBE);
    let first = frame(&mut ui);
    let kept = |ui: &Ui| ui.frame.space_orders.borrow().iter().map(|k| k.2.clone()).collect::<Vec<_>>();
    let before = kept(&ui);
    assert_eq!(before.len(), 1, "one 3D space");
    assert!(before[0].crossing && before[0].parts.is_some());
    // a new list for another reason, and hit tests: the same order is used
    let scene = ui.find("scene").unwrap();
    ui.set_style(scene, "width: 400; height: 300; background-color: #eeeeee; align-items: center; justify-content: center").unwrap();
    let second = frame(&mut ui);
    assert_ne!(first, second);
    assert_eq!(cuts(&first), cuts(&second));
    ui.hit_test(170.0, 150.0);
    ui.hit_test(230.0, 150.0);
    let after = kept(&ui);
    assert!(after.len() == 1 && std::sync::Arc::ptr_eq(&before[0], &after[0]), "not sorted again");
    // a face moves: sorted again
    let front = ui.find("front").unwrap();
    ui.set_style(front, "position: absolute; left: 0; top: 0; width: 100; height: 100; background-color: #ff0000; transform: rotateY(50deg)").unwrap();
    frame(&mut ui);
    let moved = kept(&ui);
    assert!(moved.len() == 1 && !std::sync::Arc::ptr_eq(&before[0], &moved[0]));

    // faces that do not cross: no part, the old order (the back face first)
    let mut ui = ui_with(&format!("{CUBE_CSS} .cube {{ transform: rotateY(20deg) }}"), CUBE);
    let list = frame(&mut ui);
    assert!(cuts(&list).is_empty());
    let order = kept(&ui);
    assert!(order.len() == 1 && !order[0].crossing && order[0].parts.is_none());
    assert_eq!(order[0].order, [1, 2, 0], "back, flat, front");
}
