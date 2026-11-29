//! A drag inside the app that leaves its window goes on as a drag of the
//! system, and another window of the app takes it like any drop. On the
//! headless backend: the drag out is recorded, and the system's part (the
//! drag entering the other window, the drop) is injected, as the
//! compositor would send it.

use renderfi::{Action, Ui, Value};
use rf_app::AppWindow;
use rf_platform as pf;
use std::time::Duration;

const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

fn window(platform: &mut pf::Platform, markup: &str) -> AppWindow {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let desc = pf::WindowDesc { width: 300, height: 200, ..Default::default() };
    AppWindow::open(platform, &desc, ui, None).unwrap()
}

/// Give the injected events to the windows they are for.
fn turn(platform: &mut pf::Platform, wins: &mut [&mut AppWindow]) -> Vec<Action> {
    let mut out = Vec::new();
    for e in platform.wait_events(Some(Duration::from_millis(1))) {
        for w in wins.iter_mut() {
            out.extend(w.event(&e));
        }
    }
    for w in wins.iter_mut() {
        w.ui.update(300.0, 200.0);
    }
    out
}

#[test]
fn a_card_dragged_out_of_one_window_drops_in_another() {
    let mut platform = pf::Platform::headless();
    let mut a = window(&mut platform, r#"<box><box id="card" draggable="true" drag-data="application/x-card 42" on-drag="card" style="width: 100; height: 60"/></box>"#);
    let mut b = window(&mut platform, r#"<box><box id="column" on-drop="column" drop-accept="application/x-card" style="width: 300; height: 200"/></box>"#);
    let (wa, wb) = (a.id(), b.id());
    for e in [
        pf::Event::PointerMoved { window: wa, x: 20.0, y: 20.0 },
        pf::Event::PointerButton { window: wa, x: 20.0, y: 20.0, button: pf::MouseButton::Left, pressed: true, mods: NONE },
        pf::Event::PointerMoved { window: wa, x: 60.0, y: 30.0 },
    ] {
        platform.inject(e);
    }
    let acts = turn(&mut platform, &mut [&mut a, &mut b]);
    assert!(acts.iter().any(|x| x.event == "drag-start"), "{acts:?}");
    assert_eq!(a.ui.drag_payload(), Some(("application/x-card", "42")));
    // the pointer leaves the window: the system takes the drag
    platform.inject(pf::Event::PointerMoved { window: wa, x: 320.0, y: 30.0 });
    let acts = turn(&mut platform, &mut [&mut a, &mut b]);
    assert!(acts.iter().any(|x| x.event == "drag-cancel"), "the UI's own drag ends: {acts:?}");
    let (data, actions) = a.window.drag_state().unwrap().started.expect("a drag of the system started");
    assert_eq!(actions, [pf::DragAction::Move, pf::DragAction::Copy]);
    assert_eq!(data.items.iter().find(|i| i.mime == "application/x-card").map(|i| i.bytes.clone()), Some(b"42".to_vec()));
    // the system brings it into the other window
    let mimes: Vec<String> = data.items.iter().map(|i| i.mime.clone()).collect();
    platform.inject(pf::Event::DragEnter { window: wb, x: 50.0, y: 50.0, mimes });
    let acts = turn(&mut platform, &mut [&mut a, &mut b]);
    assert!(acts.iter().any(|x| &*x.name == "column" && x.event == "drop-enter"));
    assert_eq!(b.window.drag_state().unwrap().accepted.map(|a| a.0), Some("application/x-card".to_string()), "the window accepts it");
    platform.inject_drop(wb, 60.0, 60.0, &data);
    let acts = turn(&mut platform, &mut [&mut a, &mut b]);
    let drop = acts.iter().find(|x| x.event == "drop").expect("dropped");
    assert_eq!((&*drop.name, drop.payload.clone()), ("column", Value::from("42")));
}
