//! The multiwindow app on the headless backend: events go to the window
//! they name, and data moves between the windows. Nothing touches the real
//! desktop or clipboard.

use multiwindow::{App, COLORS, Card};
use rf_platform as pf;
use std::time::Duration;

/// Runs the app's loop until no event is left.
fn pump(p: &mut pf::Platform, app: &mut App) {
    app.draw();
    loop {
        let events = p.wait_events(Some(Duration::ZERO));
        if events.is_empty() {
            return;
        }
        for e in events {
            assert!(app.event(p, e), "the app quit");
        }
        app.draw();
    }
}

fn click(p: &mut pf::Platform, window: pf::WindowId, x: f32, y: f32, button: pf::MouseButton) {
    let mods = pf::Modifiers::default();
    p.inject(pf::Event::PointerMoved { window, x, y });
    p.inject(pf::Event::PointerButton { window, x, y, button, pressed: true, mods });
    p.inject(pf::Event::PointerButton { window, x, y, button, pressed: false, mods });
}

/// The center of a node, in its window.
fn center(ui: &renderfi::Ui, id: &str) -> (f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

#[test]
fn data_moves_between_the_windows() {
    let mut p = pf::Platform::headless();
    let mut app = App::open(&mut p).unwrap();
    pump(&mut p, &mut app);
    let main = app.main.id();
    let tools = app.tools.as_ref().unwrap().id();
    assert_ne!(main, tools);
    assert!(app.main.window.last_frame().is_some() && app.tools.as_ref().unwrap().window.last_frame().is_some());

    // a click on the third swatch (tools window) sets the canvas's brush
    let (x, y) = center(&app.tools.as_ref().unwrap().ui, "swatch-2");
    click(&mut p, tools, x, y, pf::MouseButton::Left);
    pump(&mut p, &mut app);
    assert_eq!(app.brush, 2);
    // a click on the canvas adds a card in that color; the tools window counts it
    let (x, y) = center(&app.main.ui, "canvas");
    click(&mut p, main, x, y, pf::MouseButton::Left);
    pump(&mut p, &mut app);
    assert_eq!(app.cards, [Card { label: COLORS[2].0.into(), color: COLORS[2].1.into() }]);
    // the card shows its color (the data binding sets background-color)
    let card = app.main.ui.find_by_class("card")[0];
    let r = app.main.ui.layout(card).unwrap().rect;
    let (frame, w, _) = app.main.window.last_frame().unwrap();
    let px = frame[(r.y as u32 + 4) as usize * w as usize + (r.x + r.width / 2.0) as usize];
    assert_eq!(format!("#{:06x}", px & 0xff_ffff), COLORS[2].1);
    let count = app.tools.as_ref().unwrap().ui.data("count");
    assert_eq!(count.as_ref().and_then(|v| v.as_str()), Some("The canvas has 1 card(s)."));

    // drag a swatch out of the tools window: an OS drag of its color
    let (sx, sy) = center(&app.tools.as_ref().unwrap().ui, "swatch-6");
    let mods = pf::Modifiers::default();
    p.inject(pf::Event::PointerMoved { window: tools, x: sx, y: sy });
    p.inject(pf::Event::PointerButton { window: tools, x: sx, y: sy, button: pf::MouseButton::Left, pressed: true, mods });
    p.inject(pf::Event::PointerMoved { window: tools, x: sx + 20.0, y: sy });
    p.inject(pf::Event::PointerMoved { window: tools, x: 400.0, y: sy });
    pump(&mut p, &mut app);
    let started = app.tools.as_ref().unwrap().window.drag_state().unwrap().started;
    assert_eq!(started, Some((pf::MimeData::from_text(COLORS[6].1), vec![pf::DragAction::Copy])));
    // ... the system brings it over the canvas, which takes text there
    let mimes: Vec<String> = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"].map(String::from).to_vec();
    p.inject(pf::Event::DragEnter { window: main, x, y, mimes });
    pump(&mut p, &mut app);
    assert_eq!(app.main.window.drag_state().unwrap().accepted, Some((pf::mime::TEXT.to_string(), pf::DragAction::Copy)));
    p.inject_drop(main, x, y, &pf::MimeData::from_text(COLORS[6].1));
    p.inject(pf::Event::DragEnded { window: tools, action: Some(pf::DragAction::Copy) });
    pump(&mut p, &mut app);
    assert_eq!(app.cards.last(), Some(&Card { label: COLORS[6].0.into(), color: COLORS[6].1.into() }));

    // files from another app: one card each, named after the file
    p.inject(pf::Event::DragEnter { window: main, x, y, mimes: vec!["text/uri-list".into()] });
    pump(&mut p, &mut app);
    p.inject_drop(main, x, y, &pf::MimeData::new().with_paths(&["/home/me/photo.png", "/tmp/notes.txt"]));
    pump(&mut p, &mut app);
    let labels: Vec<&str> = app.cards.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, [COLORS[2].0, COLORS[6].0, "photo.png", "notes.txt"]);

    // right-click: the popup menu; its item clears the canvas and closes it
    click(&mut p, main, x, y, pf::MouseButton::Right);
    pump(&mut p, &mut app);
    let menu = app.menu.as_ref().expect("the menu opened").id();
    assert!(app.menu.as_ref().unwrap().window.last_frame().is_some());
    let (mx, my) = (20.0, 12.0);
    click(&mut p, menu, mx, my, pf::MouseButton::Left);
    pump(&mut p, &mut app);
    assert!(app.menu.is_none());
    assert!(app.cards.is_empty());

    // closing the tools window keeps the app; the button opens it again
    p.inject(pf::Event::CloseRequested { window: tools });
    pump(&mut p, &mut app);
    assert!(app.tools.is_none());
    let (bx, by) = {
        let ui = &app.main.ui;
        let b = ui.find_by_class("button")[0];
        let r = ui.layout(b).unwrap().rect;
        (r.x + 5.0, r.y + 5.0)
    };
    click(&mut p, main, bx, by, pf::MouseButton::Left);
    pump(&mut p, &mut app);
    assert!(app.tools.is_some());
    // closing the canvas quits
    p.inject(pf::Event::CloseRequested { window: main });
    let events = p.wait_events(Some(Duration::ZERO));
    assert!(!events.into_iter().all(|e| app.event(&mut p, e)));
}

#[test]
fn the_menu_waits_for_the_canvas_and_a_click_outside_closes_it() {
    let mut p = pf::Platform::headless();
    let mut app = App::open(&mut p).unwrap();
    // opened before the canvas showed a frame (as the RF_AUTOCLOSE_MS check
    // does): like on Wayland it waits, and draws once the canvas has drawn
    app.open_menu(&mut p, 300.0, 200.0, false);
    assert!(!app.menu.as_ref().unwrap().window.is_ready());
    pump(&mut p, &mut app);
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.window.is_ready() && menu.window.last_frame().is_some());
    // a click in the canvas closes it: the platform asks, the app drops it
    click(&mut p, app.main.id(), 10.0, 10.0, pf::MouseButton::Left);
    pump(&mut p, &mut app);
    assert!(app.menu.is_none());
}

#[test]
fn drag_icons_are_drawn_at_the_window_scale() {
    let one = multiwindow::swatch_icon("#ff0000", 1.0);
    assert_eq!((one.width, one.height, one.hotspot), (24, 24, (12, 12)));
    let two = multiwindow::swatch_icon("#ff0000", 2.0);
    assert_eq!((two.width, two.height, two.hotspot), (48, 48, (24, 24)));
    assert_eq!((two.pixels[0], two.pixels[48 * 24 + 24]), (0xffff_ffff, 0xffff_0000));
}
