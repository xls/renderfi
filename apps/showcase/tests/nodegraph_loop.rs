//! The node graph demo in the showcase's real window loop (`rf_app::turn`
//! on the headless platform): a node dragged by its title is drawn where
//! it is in every frame, and its wire ends at its port. (A node that a
//! widget moves without a layout once stayed where its kept piece of the
//! display list had it, while its wire followed the pointer.)
use rf_app::{App as _, Flow};
use rf_platform as pf;
use renderfi::{Cmd, DisplayList, PathVerb, Rect};
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);

fn mul(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]]
}
fn at(m: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}
/// What a list draws, on the screen: the boxes (top left and bottom right
/// corner) and the first and last point of each stroked sub-path.
fn drawn(list: &DisplayList) -> (Vec<((f32, f32), (f32, f32))>, Vec<((f32, f32), (f32, f32))>) {
    let flat = list.flatten();
    let mut stack = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0f32]];
    let (mut boxes, mut lines) = (Vec::new(), Vec::new());
    for c in &flat.cmds {
        let m = *stack.last().unwrap();
        let mut boxed = |r: &Rect| boxes.push((at(&m, r.x, r.y), at(&m, r.x + r.width, r.y + r.height)));
        match c {
            Cmd::PushTransform { transform: t, .. } => stack.push(mul(&m, t)),
            Cmd::PushTransform3d { .. } => stack.push(m),
            Cmd::PopTransform => {
                stack.pop();
            }
            Cmd::Rect { rect, .. } | Cmd::Border { rect, .. } => boxed(rect),
            Cmd::StyledBox(b) => boxed(&b.rect),
            Cmd::Path { path, transform: t, stroke: Some(_), .. } => {
                let m = mul(&m, t);
                let mut cur: Option<((f32, f32), (f32, f32))> = None;
                for v in &path.verbs {
                    let p = match *v {
                        PathVerb::MoveTo(x, y) => {
                            lines.extend(cur.take().map(|(a, b): ((f32, f32), (f32, f32))| (at(&m, a.0, a.1), at(&m, b.0, b.1))));
                            cur = Some(((x, y), (x, y)));
                            continue;
                        }
                        PathVerb::LineTo(x, y) | PathVerb::QuadTo(_, _, x, y) | PathVerb::CubicTo(_, _, _, _, x, y) => (x, y),
                        PathVerb::Close => continue,
                    };
                    if let Some(c) = &mut cur {
                        c.1 = p;
                    }
                }
                lines.extend(cur.map(|(a, b)| (at(&m, a.0, a.1), at(&m, b.0, b.1))));
            }
            _ => {}
        }
    }
    (boxes, lines)
}

fn turn(app: &mut showcase::app::App, platform: &mut pf::Platform) {
    platform.advance_clock(DISPLAY);
    assert_eq!(rf_app::turn(app, platform, Some(Duration::ZERO)), Flow::Continue);
}

#[test]
fn a_dragged_node_and_its_wire_are_drawn_where_the_node_is() {
    let mut platform = pf::Platform::headless();
    platform.set_virtual_clock(DISPLAY);
    let mut app = showcase::app::App::new();
    app.init(&mut platform).expect("a headless window");
    for _ in 0..30 {
        turn(&mut app, &mut platform);
    }
    let demo = showcase::demos::find("widgets/node-graph").unwrap();
    let stage = &mut app.window().ui;
    stage.show.open(&mut stage.ui, demo);
    for _ in 0..30 {
        turn(&mut app, &mut platform);
    }
    let window = app.window().id();
    let ui = &app.window().ui.ui;
    let noise = ui.find("noise").unwrap();
    let r = ui.screen_rect(noise).unwrap();
    let (x0, y0) = (r.x + 30.0, r.y + 8.0);
    platform.inject(pf::Event::PointerMoved { window, x: x0, y: y0 });
    turn(&mut app, &mut platform);
    platform.inject(pf::Event::PointerButton { window, x: x0, y: y0, button: pf::MouseButton::Left, pressed: true, mods: pf::Modifiers::default() });
    turn(&mut app, &mut platform);
    for i in 1..=12 {
        let (x, y) = (x0 + 9.0 * i as f32, y0 + 7.0 * i as f32);
        platform.inject(pf::Event::PointerMoved { window, x, y });
        turn(&mut app, &mut platform);
        let ui = &mut app.window().ui.ui;
        let r = ui.screen_rect(noise).unwrap();
        let (boxes, lines) = drawn(&ui.display_list().clone());
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.75 && (a.1 - b.1).abs() < 0.75;
        let ok = boxes.iter().any(|b| near(b.0, (r.x, r.y)) && near(b.1, (r.x + r.width, r.y + r.height)));
        let port = ui.select("#noise node-port").unwrap()[0];
        let p = ui.screen_rect(port).unwrap();
        let end = (p.x + p.width, p.y + p.height / 2.0);
        let wire = lines.iter().any(|l| near(l.0, end) || near(l.1, end));
        assert!(ok, "move {i}: the node is not drawn at its place {r:?}");
        assert!(wire, "move {i}: no wire ends at the port {p:?}");
    }
    platform.inject(pf::Event::PointerButton { window, x: x0 + 108.0, y: y0 + 84.0, button: pf::MouseButton::Left, pressed: false, mods: pf::Modifiers::default() });
    turn(&mut app, &mut platform);
    // (the demo snaps to 10: 108 pixels to the right, from 10, is 120)
    let ui = &app.window().ui.ui;
    assert_eq!(ui.get(noise, "x").unwrap(), renderfi::Value::Float(120.0));
}
