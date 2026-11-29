//! Children a native widget places with a transform and an opacity
//! (placing.rs): the display list, what a move costs, hit testing, timers
//! and the pointer over children.

use crate::native::*;
use crate::{Input, PointerButton, Ui};
use rf_render::{Cmd, DisplayList, Fill};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Puts its children side by side, 100 wide, each drawn the way `how` says.
struct Fan {
    how: Vec<(Matrix, f32)>,
    space: ChildSpace,
    /// Events the widget got: (name, x).
    seen: Arc<std::sync::Mutex<Vec<(&'static str, f32)>>>,
    frames: Arc<AtomicUsize>,
}

type Matrix = [f32; 16];

impl NativeWidget for Fan {
    fn places_children(&self) -> bool {
        true
    }
    fn sees_child_pointers(&self) -> bool {
        true
    }
    fn layout(&mut self, _cx: &mut WidgetCx, _size: Size, children: &mut Children) {
        for i in 0..children.len() {
            let rect = Rect::new(i as f32 * 100.0, 0.0, 100.0, 100.0);
            match self.how.get(i) {
                Some((m, opacity)) => children.place_with(i, rect, *m, *opacity),
                None => children.place(i, rect),
            }
        }
        children.set_space(self.space.clone());
    }
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        p.rect(Rect::new(0.0, 0.0, cx.size().width, cx.size().height), 0xFF20_2020);
    }
    fn event(&mut self, _cx: &mut WidgetCx, e: &Event) -> Handled {
        let mut seen = self.seen.lock().unwrap();
        match e {
            Event::PointerDown { x, .. } => seen.push(("down", *x)),
            Event::PointerMove { x, .. } => seen.push(("move", *x)),
            Event::PointerEnter => seen.push(("enter", 0.0)),
            Event::PointerLeave => seen.push(("leave", 0.0)),
            Event::Frame { time } => {
                self.frames.fetch_add(1, Ordering::SeqCst);
                seen.push(("frame", *time as f32));
            }
            _ => {}
        }
        Handled::No
    }
}

struct Made {
    ui: Ui,
    seen: Arc<std::sync::Mutex<Vec<(&'static str, f32)>>>,
    frames: Arc<AtomicUsize>,
}

const TWO: &str = r#"<fan id="fan" style="width: 300; height: 100">
    <box id="a" style="background-color: #ff0000"/>
    <box id="b" style="background-color: #0000ff"><box id="b1" style="width: 20; height: 20; background-color: #00ff00"/><text id="b2" text="two"/></box>
  </fan>"#;

fn made(markup: &str) -> Made {
    let mut ui = Ui::with_threads(1);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let frames = Arc::new(AtomicUsize::new(0));
    let (s, f) = (seen.clone(), frames.clone());
    ui.register_native("fan", "box", Vec::new(), &[], move |_| Box::new(Fan { how: Vec::new(), space: ChildSpace::default(), seen: s.clone(), frames: f.clone() })).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    Made { ui, seen, frames }
}

fn frame(ui: &mut Ui) -> DisplayList {
    ui.update(400.0, 300.0);
    ui.display_list().clone()
}

/// Place the children again with `how` and `space` (a layout).
fn place(ui: &mut Ui, how: Vec<(Matrix, f32)>, space: ChildSpace) {
    let fan = ui.find("fan").unwrap();
    ui.with_native::<Fan, _>(fan, |w, cx| {
        (w.how, w.space) = (how, space);
        cx.request_layout();
    });
}

fn solid_rects(list: &DisplayList) -> Vec<(f32, u32)> {
    list.cmds.iter().filter_map(|c| if let Cmd::Rect { rect, fill: Fill::Solid(c), .. } = c { Some((rect.x, *c)) } else { None }).collect()
}

#[test]
fn a_placed_transform_goes_into_the_display_list() {
    let mut m = made(TWO);
    // only moved, at rest: the box is drawn at the new place, no transform
    place(&mut m.ui, vec![(matrix::translate(30.0, 0.0, 0.0), 1.0)], ChildSpace::default());
    let list = frame(&mut m.ui);
    assert!(!list.cmds.iter().any(|c| matches!(c, Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } | Cmd::PushLayer(_))), "{:?}", list.cmds);
    assert!(solid_rects(&list).contains(&(30.0, 0xFFFF_0000)), "{:?}", solid_rects(&list));

    // turned in the plane: a 2D transform around the middle of the box
    place(&mut m.ui, vec![(matrix::rotate(0.0, 0.0, 1.0, 90.0), 1.0)], ChildSpace::default());
    let list = frame(&mut m.ui);
    let turns: Vec<_> = list.cmds.iter().filter_map(|c| if let Cmd::PushTransform { transform, animating } = c { Some((*transform, *animating)) } else { None }).collect();
    assert_eq!(turns.len(), 1);
    let (t, animating) = turns[0];
    assert!(!animating);
    // the middle (50, 50) stays, the corner (0, 0) goes to (100, 0)
    let at = |x: f32, y: f32| rf_render::map_point(&t, x, y);
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    assert!(near(at(50.0, 50.0), (50.0, 50.0)) && near(at(0.0, 0.0), (100.0, 0.0)), "{t:?}");

    // out of the plane, with the widget's perspective: a 3D push
    let space = ChildSpace { perspective: Some(400.0), ..ChildSpace::default() };
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 40.0), 1.0)], space);
    let list = frame(&mut m.ui);
    let pushes: Vec<_> = list.cmds.iter().filter_map(|c| if let Cmd::PushTransform3d { matrix, flatten, .. } = c { Some((*matrix, *flatten)) } else { None }).collect();
    assert_eq!(pushes.len(), 1);
    assert!(pushes[0].1, "not a shared space: flat");
    assert!(!rf_render::effect::is_2d(&pushes[0].0));
    // the eye looks at the middle of the widget (150, 50): that point of
    // the plane z = 0 stays where it is
    let eye = rf_render::effect::perspective3d(400.0);
    let h = rf_render::effect::homography(&eye);
    assert_eq!(rf_render::effect::map_point3d(&h, 0.0, 0.0), Some((0.0, 0.0)));

    // opacity: one leaf fades by colour, a child with children as one picture
    place(&mut m.ui, vec![(matrix::IDENTITY, 0.5), (matrix::IDENTITY, 0.5)], ChildSpace::default());
    let list = frame(&mut m.ui);
    assert!(solid_rects(&list).contains(&(0.0, 0x80FF_0000)), "the leaf keeps the cheap path: {:?}", solid_rects(&list));
    let layers: Vec<_> = list.cmds.iter().filter_map(|c| if let Cmd::PushLayer(l) = c { Some(l.opacity) } else { None }).collect();
    assert_eq!(layers, [0.5], "the child with two children fades as one picture");

    // opacity 0: not drawn
    place(&mut m.ui, vec![(matrix::IDENTITY, 0.0)], ChildSpace::default());
    let list = frame(&mut m.ui);
    assert!(!solid_rects(&list).iter().any(|(_, c)| *c & 0xFF_FFFF == 0xFF_0000));
}

/// A kept picture and its cache key.
type Kept = (Arc<DisplayList>, Option<(u64, u64)>);

/// The chunk of the layer of each moving child, in list order.
fn chunks(list: &DisplayList) -> Vec<Kept> {
    let mut out = Vec::new();
    for (i, c) in list.cmds.iter().enumerate() {
        if let (Cmd::PushLayer(l), Some(Cmd::List { list, .. })) = (c, list.cmds.get(i + 1)) {
            out.push((list.clone(), l.cache));
        }
    }
    out
}

#[test]
fn moving_placed_children_styles_lays_out_and_records_nothing() {
    let mut m = made(TWO);
    let fan = m.ui.find("fan").unwrap();
    let moving = ChildSpace { animating: true, ..ChildSpace::default() };
    place(&mut m.ui, vec![(matrix::IDENTITY, 1.0), (matrix::IDENTITY, 1.0)], moving.clone());
    let first = frame(&mut m.ui);
    let kept = chunks(&first);
    assert_eq!(kept.len(), 2, "each moving child is a kept layer: {:?}", first.cmds);
    let before = m.ui.native_stats(fan).unwrap();
    let state = m.ui.paint_state();

    for step in 1..=5 {
        let x = step as f32 * 7.5;
        m.ui.with_native::<Fan, _>(fan, |_, cx| {
            cx.move_child(0, matrix::translate(x, 0.0, 0.0), 1.0);
            cx.move_child(1, matrix::translate(x, 0.0, 0.0), 1.0 - step as f32 * 0.1);
        });
        m.ui.update(400.0, 300.0);
        assert_ne!(m.ui.paint_state(), state, "step {step}: the picture changed");
        let stats = m.ui.stats();
        assert!(!stats.relayout && stats.styled == 0, "step {step}: no style, no layout ({stats:?})");
        let list = m.ui.display_list().clone();
        let now = chunks(&list);
        assert_eq!(now.len(), 2);
        for (a, b) in kept.iter().zip(&now) {
            assert!(Arc::ptr_eq(&a.0, &b.0), "step {step}: the child's picture is not recorded again");
            assert_eq!(a.1, b.1, "step {step}: the same cache key, so a GPU keeps the texture");
        }
        // the moves are in the list: a transform that says it animates
        let moves: Vec<f32> = list.cmds.iter().filter_map(|c| if let Cmd::PushTransform { transform, animating: true } = c { Some(transform[4]) } else { None }).collect();
        assert_eq!(moves, [x, x], "step {step}");
        let fade: Vec<f32> = list.cmds.iter().filter_map(|c| if let Cmd::PushLayer(l) = c { Some(l.opacity) } else { None }).collect();
        assert!((fade[1] - (1.0 - step as f32 * 0.1)).abs() < 1e-6);
    }
    let after = m.ui.native_stats(fan).unwrap();
    assert_eq!((after.layouts, after.paints, after.measures), (before.layouts, before.paints, before.measures), "the widget is not asked again");

    // something inside a child changes: only that child is recorded again
    let b1 = m.ui.find("b1").unwrap();
    m.ui.set(b1, "background-color", rf_core::Value::Color(0xFFFF_FF00)).unwrap();
    let list = frame(&mut m.ui);
    let now = chunks(&list);
    assert!(Arc::ptr_eq(&kept[0].0, &now[0].0), "the other child keeps its picture");
    assert!(!Arc::ptr_eq(&kept[1].0, &now[1].0), "the changed child is recorded again");

    // at rest again: no layers, the children are drawn sharp in place
    m.ui.with_native::<Fan, _>(fan, |_, cx| {
        cx.set_child_space(ChildSpace::default());
        cx.move_child(0, matrix::IDENTITY, 1.0);
        cx.move_child(1, matrix::IDENTITY, 1.0);
    });
    let list = frame(&mut m.ui);
    assert!(!list.cmds.iter().any(|c| matches!(c, Cmd::PushLayer(_) | Cmd::PushTransform { .. })), "{:?}", list.cmds);
}

/// A widget at rest that moves a child step by step (a node graph drags a
/// node): the child is drawn at each new place. Its kept piece holds the
/// commands at the old place, so a move must drop it; a list of kept
/// pieces is the same as a list made from nothing after every move.
#[test]
fn a_child_moved_at_rest_is_drawn_at_its_new_place() {
    let mut m = made(TWO);
    m.ui.frame.keep_from(2);
    let fan = m.ui.find("fan").unwrap();
    // new lists where only the other child moves: `b` is recorded twice
    // unchanged and becomes a kept piece
    for x in [1.0, 2.0, 3.0] {
        m.ui.with_native::<Fan, _>(fan, |_, cx| cx.move_child(0, matrix::translate(x, 0.0, 0.0), 1.0));
        frame(&mut m.ui);
    }
    assert!(m.ui.frame.kept_pieces() > 0, "the test needs kept pieces");
    for step in 1..=6 {
        let x = step as f32 * 10.0;
        m.ui.with_native::<Fan, _>(fan, |_, cx| cx.move_child(1, matrix::translate(x, 2.0 * x, 0.0), 1.0));
        let list = frame(&mut m.ui);
        let blue: Vec<(f32, f32)> = list.flatten().cmds.iter().filter_map(|c| if let Cmd::Rect { rect, fill: Fill::Solid(0xFF00_00FF), .. } = c { Some((rect.x, rect.y)) } else { None }).collect();
        assert_eq!(blue, [(100.0 + x, 2.0 * x)], "step {step}: the moved child is drawn where it was moved to");
        crate::kept_tests::check(&mut m.ui, &format!("step {step}"));
    }
}

#[test]
fn hit_tests_and_screen_places_go_through_the_placed_transform() {
    let mut m = made(TWO);
    let (fan, a, b) = (m.ui.find("fan").unwrap(), m.ui.find("a").unwrap(), m.ui.find("b").unwrap());
    assert_eq!((m.ui.hit_test(50.0, 50.0), m.ui.hit_test(250.0, 50.0)), (Some(a), Some(fan)));
    // `a` moved 200 to the right
    place(&mut m.ui, vec![(matrix::translate(200.0, 0.0, 0.0), 1.0)], ChildSpace::default());
    m.ui.update(400.0, 300.0);
    assert_eq!((m.ui.hit_test(50.0, 50.0), m.ui.hit_test(250.0, 50.0)), (Some(fan), Some(a)));
    let r = m.ui.screen_rect(a).unwrap();
    assert_eq!((r.x, r.y, r.width, r.height), (200.0, 0.0, 100.0, 100.0));

    // scaled to half around its middle: only the middle half is hit
    place(&mut m.ui, vec![(matrix::scale(0.5, 0.5, 1.0), 1.0)], ChildSpace::default());
    m.ui.update(400.0, 300.0);
    assert_eq!((m.ui.hit_test(10.0, 10.0), m.ui.hit_test(50.0, 50.0)), (Some(fan), Some(a)));
    let r = m.ui.screen_rect(a).unwrap();
    assert_eq!((r.x, r.y, r.width, r.height), (25.0, 25.0, 50.0, 50.0));

    // both at the same place: tree order, the given order, opacity 0
    let over = matrix::translate(-100.0, 0.0, 0.0);
    place(&mut m.ui, vec![(matrix::IDENTITY, 1.0), (over, 1.0)], ChildSpace::default());
    m.ui.update(400.0, 300.0);
    assert_eq!(m.ui.hit_test(80.0, 80.0), Some(b), "the later child is on top");
    place(&mut m.ui, vec![(matrix::IDENTITY, 1.0), (over, 1.0)], ChildSpace { order: Some(vec![1, 0]), ..ChildSpace::default() });
    let list = frame(&mut m.ui);
    assert_eq!(m.ui.hit_test(80.0, 80.0), Some(a), "the widget put `a` last: on top");
    let colors: Vec<u32> = solid_rects(&list).iter().map(|r| r.1).filter(|c| *c == 0xFFFF_0000 || *c == 0xFF00_00FF).collect();
    assert_eq!(colors, [0xFF00_00FF, 0xFFFF_0000], "and it is painted last");
    place(&mut m.ui, vec![(matrix::IDENTITY, 1.0), (over, 0.0)], ChildSpace::default());
    m.ui.update(400.0, 300.0);
    assert_eq!(m.ui.hit_test(80.0, 80.0), Some(a), "a child with opacity 0 is not hit");

    // one 3D space: the child that is nearer to the eye is in front
    let space = ChildSpace { perspective: Some(500.0), shared: true, ..ChildSpace::default() };
    let near = matrix::mul(&over, &matrix::translate(0.0, 0.0, 50.0));
    place(&mut m.ui, vec![(matrix::translate(0.0, 0.0, 80.0), 1.0), (near, 1.0)], space.clone());
    let list = frame(&mut m.ui);
    assert_eq!(m.ui.hit_test(60.0, 50.0), Some(a), "`a` is nearer");
    assert!(list.cmds.iter().any(|c| matches!(c, Cmd::PushTransform3d { flatten: false, .. })));
    place(&mut m.ui, vec![(matrix::translate(0.0, 0.0, 20.0), 1.0), (near, 1.0)], space.clone());
    m.ui.update(400.0, 300.0);
    assert_eq!(m.ui.hit_test(60.0, 50.0), Some(b), "now `b` is nearer");

    // a turned child under perspective: the round trip through the plane
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 50.0), 1.0)], space.clone());
    m.ui.update(400.0, 300.0);
    let h = m.ui.node_to_screen_3d(a).unwrap();
    let (sx, sy) = rf_render::effect::map_point3d(&h, 20.0, 30.0).unwrap();
    assert_eq!(m.ui.hit_test(sx, sy), Some(a));
    let (x, y) = m.ui.screen_point_to_node(a, sx, sy).unwrap();
    assert!((x - 20.0).abs() < 1e-2 && (y - 30.0).abs() < 1e-2, "{x} {y}");
    // turned by 50 degrees it is narrower than its box
    let r = m.ui.screen_rect(a).unwrap();
    assert!(r.width < 90.0, "{r:?}");

    // a hidden back face is not drawn and not hit
    let hidden = ChildSpace { backface_hidden: true, ..space };
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 180.0), 1.0)], hidden);
    m.ui.update(400.0, 300.0);
    assert_eq!(m.ui.hit_test(50.0, 50.0), Some(fan));
}

#[test]
fn the_placed_transform_comes_on_top_of_the_css_transform() {
    let mut m = made(
        r#"<fan id="fan" style="width: 300; height: 100">
             <box id="a" style="background-color: #ff0000; transform: scale(0.5); opacity: 0.5"/>
           </fan>"#,
    );
    let a = m.ui.find("a").unwrap();
    place(&mut m.ui, vec![(matrix::translate(100.0, 0.0, 0.0), 0.5)], ChildSpace::default());
    let list = frame(&mut m.ui);
    let r = m.ui.screen_rect(a).unwrap();
    assert_eq!((r.x, r.y, r.width, r.height), (125.0, 25.0, 50.0, 50.0));
    // 0.5 * 0.5 of the alpha
    assert!(solid_rects(&list).iter().any(|(_, c)| *c == 0x40FF_0000), "{:?}", solid_rects(&list));
}

#[test]
fn ticks_come_without_a_repaint_and_timers_wake_the_app() {
    let mut m = made(TWO);
    let fan = m.ui.find("fan").unwrap();
    let _ = frame(&mut m.ui);
    let paints = m.ui.native_stats(fan).unwrap().paints;
    assert_eq!(m.ui.next_frame_in(), None);
    assert!(!m.ui.is_animating());

    // a tick: with the next frame, and the widget is not painted for it
    m.ui.with_native::<Fan, _>(fan, |_, cx| cx.request_tick());
    assert!(m.ui.is_animating());
    let _ = frame(&mut m.ui);
    let _ = frame(&mut m.ui);
    assert_eq!(m.frames.load(Ordering::SeqCst), 1);
    assert!(!m.ui.is_animating(), "it did not ask again");
    assert_eq!(m.ui.native_stats(fan).unwrap().paints, paints);

    // a timer: nothing runs before its time, and the app knows how long to sleep
    m.ui.with_native::<Fan, _>(fan, |_, cx| cx.request_tick_at(5.0));
    assert!(!m.ui.is_animating());
    assert_eq!(m.ui.next_frame_in(), Some(5.0));
    m.ui.set_time(3.0);
    let _ = frame(&mut m.ui);
    assert_eq!((m.frames.load(Ordering::SeqCst), m.ui.next_frame_in()), (1, Some(2.0)));
    m.ui.set_time(5.25);
    m.ui.update(400.0, 300.0);
    assert_eq!((m.frames.load(Ordering::SeqCst), m.ui.next_frame_in()), (2, None));
    assert_eq!(m.seen.lock().unwrap().last(), Some(&("frame", 5.25)));
    assert_eq!(m.ui.native_stats(fan).unwrap().paints, paints);
}

#[test]
fn a_widget_can_see_the_pointer_over_its_children() {
    let mut m = made(TWO);
    let a = m.ui.find("a").unwrap();
    m.ui.input(Input::PointerMove { x: 350.0, y: 50.0 });
    assert!(m.seen.lock().unwrap().is_empty(), "outside the widget");
    m.ui.input(Input::PointerMove { x: 40.0, y: 50.0 });
    assert_eq!(m.ui.hit_test(40.0, 50.0), Some(a));
    m.ui.input(Input::PointerDown { x: 40.0, y: 50.0, button: PointerButton::Primary, mods: Default::default() });
    m.ui.input(Input::PointerMove { x: 250.0, y: 50.0 });
    m.ui.input(Input::PointerMove { x: 350.0, y: 50.0 });
    let seen = m.seen.lock().unwrap().clone();
    // over the child the widget is entered and gets moves and presses in
    // its own coordinates; over itself it goes on; outside it is left
    assert_eq!(seen, [("enter", 0.0), ("move", 40.0), ("down", 40.0), ("move", 250.0), ("leave", 0.0)]);
}

/// A widget with a shared 3D space and a child it lists in its paint
/// order (the arrows of a carousel). When two children of the space cross
/// they are drawn in parts. The listed child was dropped from the list in
/// those frames: nothing of it was drawn.
#[test]
fn a_listed_child_is_drawn_after_children_that_cross() {
    let three = r#"<fan id="fan" style="width: 300; height: 100">
        <box id="a" style="background-color: #ff0000"/>
        <box id="b" style="background-color: #0000ff"/>
        <box id="c" style="background-color: #00ff00"/>
      </fan>"#;
    let mut m = made(three);
    let (red, blue, green) = (0xFFFF_0000, 0xFF00_00FF, 0xFF00_FF00);
    let faces = |list: &DisplayList| solid_rects(&list.flatten()).iter().map(|r| r.1).filter(|c| [red, blue, green].contains(c)).collect::<Vec<u32>>();
    let parts = |list: &DisplayList| list.flatten().cmds.iter().filter(|c| matches!(c, Cmd::PushTransform3d { cut: Some(_), .. })).count();
    let space = ChildSpace { perspective: Some(500.0), shared: true, order: Some(vec![2]), ..ChildSpace::default() };
    // `b` is moved onto `a`. Turned to the same side they do not cross.
    let onto = |degrees: f32| matrix::mul(&matrix::translate(-100.0, 0.0, 0.0), &matrix::rotate(0.0, 1.0, 0.0, degrees));
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 40.0), 1.0), (onto(40.0), 1.0)], space.clone());
    let list = frame(&mut m.ui);
    assert_eq!((parts(&list), faces(&list).last().copied(), faces(&list).len()), (0, Some(green), 3));
    // turned to opposite sides they go through each other: one of them is
    // in two parts, and the listed child is still there, after them
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 40.0), 1.0), (onto(-40.0), 1.0)], space.clone());
    let list = frame(&mut m.ui);
    assert_eq!(parts(&list), 2);
    let drawn = faces(&list);
    assert!(drawn == [red, blue, red, green] || drawn == [blue, red, blue, green], "{drawn:x?}");
    let c = m.ui.find("c").unwrap();
    assert_eq!(m.ui.render(400, 300, 1.0).pixel(250, 50), green);
    assert_eq!(m.ui.hit_test(250.0, 50.0), Some(c));
    // a listed child that lies over the space is on top of every part
    place(&mut m.ui, vec![(matrix::rotate(0.0, 1.0, 0.0, 40.0), 1.0), (onto(-40.0), 1.0), (matrix::translate(-200.0, 0.0, 0.0), 1.0)], space);
    let list = frame(&mut m.ui);
    assert_eq!((parts(&list), faces(&list).last().copied()), (2, Some(green)));
    assert_eq!(m.ui.render(400, 300, 1.0).pixel(50, 50), green);
    assert_eq!(m.ui.hit_test(50.0, 50.0), Some(c));
}
