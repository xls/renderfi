//! The viewer without a window: the picture's size at every display
//! scale, the gestures, the panel, and that an idle viewer draws nothing.

use super::*;
use renderfi::{Input, PointerButton};

const W: f32 = 1280.0;
const H: f32 = 800.0;

fn viewer() -> Viewer {
    let mut v = Viewer::new();
    v.ui.update(W, H);
    let warnings = v.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    v
}

/// Give the viewer a frame `dt` seconds after the last: the canvas moves
/// what moves. True when it still asks for frames.
fn frame(v: &mut Viewer, dt: f64) -> bool {
    let now = v.ui.now();
    v.ui.set_time(now + dt);
    // (a widget gets its frame event once a frame was made)
    let _ = v.ui.prepare_frame(W, H);
    v.ui.is_animating()
}

fn orbit(v: &mut Viewer) -> stage::Orbit {
    let stage = v.stage();
    v.ui.with_native::<Stage, _>(stage, |s, _| s.orbit()).unwrap()
}

fn click(v: &mut Viewer, id: &str) {
    let r = v.ui.layout(v.ui.find(id).unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    v.ui.input(Input::PointerMove { x, y });
    let mut actions = v.ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() });
    actions.extend(v.ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    for a in &actions {
        v.action(a);
    }
    v.ui.update(W, H);
}

#[test]
fn the_picture_has_the_size_the_canvas_is_shown_at_in_device_pixels() {
    let mut v = viewer();
    // the window covers the canvas: at 125, 150 and 200 % the target has
    // that many more pixels, so it is shown 1:1 (the old demo made 320 x
    // 240 targets at every scale: stretched, blurred)
    for (scale, want) in [(1.0, (1280, 800)), (1.25, (1600, 1000)), (1.5, (1920, 1200)), (2.0, (2560, 1600))] {
        let (w, h, scene) = v.take_scene(scale).expect("a new size: a new picture");
        assert_eq!((w, h), want, "at {scale}");
        assert_eq!(scene.samples, 4, "with MSAA");
        assert!(v.take_scene(scale).is_none(), "nothing changed: no new picture");
    }
}

#[test]
fn a_drag_turns_the_camera_and_the_wheel_zooms() {
    let mut v = viewer();
    let _ = v.take_scene(1.0);
    let before = orbit(&mut v);
    // a drag on the canvas, away from the panel: the core's pan gesture
    let (x, y) = (400.0, 400.0);
    let mut actions = Vec::new();
    actions.extend(v.ui.input(Input::PointerMove { x, y }));
    actions.extend(v.ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() }));
    for i in 1..=10 {
        actions.extend(v.ui.input(Input::PointerMove { x: x + 10.0 * i as f32, y: y + 3.0 * i as f32 }));
    }
    actions.extend(v.ui.input(Input::PointerUp { x: x + 100.0, y: y + 30.0, button: PointerButton::Primary }));
    let events: Vec<_> = actions.iter().filter(|a| &*a.name == "stage.pan").map(|a| a.event).collect();
    assert_eq!(events.first(), Some(&"pan-start"), "{events:?}");
    assert_eq!(events.last(), Some(&"pan-end"));
    for a in &actions {
        v.action(a);
    }
    let after = orbit(&mut v);
    assert!((after.yaw - (before.yaw - 100.0 * 0.008)).abs() < 1e-3, "{before:?} {after:?}");
    assert!(after.pitch > before.pitch, "dragged down: the camera goes up");
    assert!(v.take_scene(1.0).is_some(), "a new camera: a new picture");

    // the wheel over the canvas: the camera eases out, frame by frame
    v.ui.input(Input::Wheel { dx: 0.0, dy: 120.0 });
    let start = orbit(&mut v).distance;
    assert!(frame(&mut v, 0.016));
    for _ in 0..60 {
        frame(&mut v, 0.016);
    }
    let end = orbit(&mut v).distance;
    assert!(end > start * 1.2 && end <= stage::FAR, "{start} {end}");
}

#[test]
fn the_panel_picks_the_material_the_shape_and_the_environment() {
    let mut v = viewer();
    let _ = v.take_scene(1.0);
    click(&mut v, "material-1");
    assert_eq!((v.look.material, v.look.roughness), (1, MATERIALS[1].roughness));
    let (_, _, scene) = v.take_scene(1.0).expect("a new material: a new picture");
    let m = scene.draws.last().and_then(|d| d.material.clone()).expect("the shape has a material");
    assert_eq!((m.metallic, m.roughness), (1.0, MATERIALS[1].roughness));
    click(&mut v, "shape-2");
    click(&mut v, "env-2");
    assert_eq!((v.look.shape, v.look.environment), (2, 2));
    let root = v.ui.find("root").unwrap();
    assert!(v.ui.has_class(root, "env-night") && !v.ui.has_class(root, "env-studio"));
    assert!(v.ui.has_class(v.ui.find("env-2").unwrap(), "on"));
    // the roughness: a press on its track sets it
    let track = v.ui.layout(v.ui.find("rough").unwrap()).unwrap().rect;
    let (x, y) = (track.x + track.width * 0.75, track.y + track.height / 2.0);
    for a in v.ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() }) {
        v.action(&a);
    }
    v.ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    assert!((v.look.roughness - 0.75).abs() < 0.01, "{}", v.look.roughness);
}

#[test]
fn with_the_turntable_off_an_idle_viewer_asks_for_no_frames() {
    let mut v = viewer();
    let _ = v.take_scene(1.0);
    // the turntable is on from the start: every frame turns the shape
    for _ in 0..3 {
        assert!(frame(&mut v, 0.016));
    }
    let turned = orbit(&mut v).turn;
    assert!(turned > 0.0);
    assert!(v.take_scene(1.0).is_some());
    // off (the switch): no frames, no pictures
    click(&mut v, "spin-row");
    assert!(!v.ui.has_class(v.ui.find("spin").unwrap(), "on"));
    // (the switch's knob slides for 200 ms)
    frame(&mut v, 0.5);
    frame(&mut v, 0.016);
    assert!(!frame(&mut v, 0.016), "nothing moves: no frames are asked for");
    let _ = v.take_scene(1.0);
    assert!(v.take_scene(1.0).is_none());
    assert!(!frame(&mut v, 1.0));
    assert_eq!(orbit(&mut v).turn, turned);
}
