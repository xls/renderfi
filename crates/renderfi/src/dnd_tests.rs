//! Drag and drop inside the app: sources with `drag-data`, the same drop
//! targets as for drags from other apps, the picture under the pointer,
//! Escape, auto-scroll and the HTML preset's drag events.

use crate::*;

fn press(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() })
}

fn move_to(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerMove { x, y })
}

fn lift(ui: &mut Ui, t: f64, x: f32, y: f32) -> Vec<Action> {
    ui.set_time(t);
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary })
}

fn events(acts: &[Action], name: &str) -> Vec<&'static str> {
    acts.iter().filter(|a| &*a.name == name).map(|a| a.event).collect()
}

/// Two lists of cards side by side and a bin that takes only files.
const BOARD: &str = r#"<box style="flex-direction: row; gap: 20; padding: 10">
  <box id="todo" on-drop="todo" drop-accept="application/x-card" style="width: 150; height: 300; flex-direction: column; gap: 4">
    <box id="c1" draggable="true" drag-data="application/x-card 1" on-drag="card" on-click="open" style="height: 40; background-color: #ff0000"/>
    <box id="c2" draggable="true" drag-data="application/x-card 2" on-drag="card" style="height: 40"/>
  </box>
  <box id="done" on-drop="done" drop-accept="application/x-card" style="width: 150; height: 300"/>
  <box id="bin" on-drop="bin" drop-accept="files" style="width: 100; height: 300"/>
</box>"#;

fn board() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("s", ".zone:drop-target { background-color: #00ff00 } box:dragging { opacity: 0.5 }").unwrap();
    let root = ui.load_markup(BOARD).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(600.0, 400.0);
    ui
}

fn has_state(ui: &Ui, n: NodeId, bit: u32) -> bool {
    ui.input.states.get(&n).is_some_and(|s| s & bit != 0)
}

#[test]
fn a_card_moves_to_another_list() {
    let mut ui = board();
    let (c1, todo, done) = (ui.find("c1").unwrap(), ui.find("todo").unwrap(), ui.find("done").unwrap());
    press(&mut ui, 0.0, 50.0, 30.0);
    assert!(move_to(&mut ui, 0.01, 52.0, 30.0).is_empty(), "below the threshold");
    let a = move_to(&mut ui, 0.02, 60.0, 30.0);
    assert_eq!(events(&a, "card"), ["drag-start"]);
    assert_eq!(a.iter().find(|a| a.event == "drag-start").unwrap().payload, Value::from("1"));
    assert_eq!(events(&a, "todo"), ["drop-enter"], "its own list takes it");
    assert_eq!(ui.drag_payload(), Some(("application/x-card", "1")));
    assert_eq!(ui.drag_source(), Some(c1));
    assert!(has_state(&ui, c1, rf_markup::state::DRAGGING), ":dragging");
    assert!(has_state(&ui, todo, rf_markup::state::DROP_TARGET));
    // a picture of the card follows the pointer, drawn last
    ui.update(600.0, 400.0);
    let at = |ui: &mut Ui| match ui.display_list().cmds.iter().rev().find_map(|c| if let rf_render::Cmd::List { offset, .. } = c { Some(*offset) } else { None }) {
        Some(o) => o,
        None => panic!("no picture"),
    };
    assert_eq!(at(&mut ui), (20.0, 10.0), "held where the press was");
    let a = move_to(&mut ui, 0.1, 240.0, 100.0);
    assert_eq!((events(&a, "todo"), events(&a, "done"), events(&a, "card")), (vec!["drop-leave"], vec!["drop-enter"], vec!["drag"]));
    assert_eq!(a.iter().find(|a| a.event == "drag").unwrap().target, done);
    ui.update(600.0, 400.0);
    assert_eq!(at(&mut ui), (200.0, 80.0));
    // the bin takes files only: no target there
    let a = move_to(&mut ui, 0.2, 400.0, 100.0);
    assert_eq!(events(&a, "done"), ["drop-leave"]);
    assert!(events(&a, "bin").is_empty() && ui.drop_target().is_none());
    move_to(&mut ui, 0.3, 240.0, 100.0);
    let a = lift(&mut ui, 0.4, 240.0, 100.0);
    let drop = a.iter().find(|a| a.event == "drop").unwrap();
    assert_eq!((&*drop.name, drop.node, drop.payload.clone()), ("done", done, Value::from("1")));
    let end = a.iter().find(|a| a.event == "drag-end").unwrap();
    assert_eq!((end.target, end.payload.clone()), (done, Value::Bool(true)));
    assert!(events(&a, "open").is_empty(), "a drag is not a click");
    assert!(!has_state(&ui, c1, rf_markup::state::DRAGGING) && !has_state(&ui, done, rf_markup::state::DROP_TARGET));
    assert!(ui.frame.ghost.is_none() && ui.drag_payload().is_none());
    assert_eq!(ui.drop_data(), Some(("application/x-card", &b"1"[..])));
    // a plain click still clicks
    press(&mut ui, 1.0, 50.0, 30.0);
    assert_eq!(events(&lift(&mut ui, 1.05, 50.0, 30.0), "open"), ["click"]);
}

#[test]
fn escape_and_a_cancelled_pointer_end_a_drag_without_a_drop() {
    let mut ui = board();
    press(&mut ui, 0.0, 50.0, 30.0);
    move_to(&mut ui, 0.1, 240.0, 100.0);
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    assert_eq!((events(&a, "done"), events(&a, "card")), (vec!["drop-leave"], vec!["drag-cancel"]));
    let a = lift(&mut ui, 0.2, 240.0, 100.0);
    assert!(a.iter().all(|a| a.event != "drop"), "{a:?}");
    assert!(ui.frame.ghost.is_none());
    // the system takes the pointer (the drag left the window): the same
    press(&mut ui, 1.0, 50.0, 30.0);
    move_to(&mut ui, 1.1, 240.0, 100.0);
    let a = ui.input(Input::PointerCancel);
    assert_eq!(events(&a, "card"), ["drag-cancel"]);
    assert!(ui.drag_payload().is_none());
}

#[test]
fn a_drop_zone_takes_the_same_type_from_another_app() {
    let mut ui = board();
    let done = ui.find("done").unwrap();
    ui.input(Input::DropEnter { x: 240.0, y: 100.0, mimes: vec!["application/x-card".into()] });
    assert_eq!(ui.drop_accept().as_deref(), Some("application/x-card"));
    let a = ui.input(Input::Drop { x: 240.0, y: 100.0, mime: "application/x-card".into(), data: b"7".to_vec() });
    let drop = a.iter().find(|a| a.event == "drop").unwrap();
    assert_eq!((drop.node, drop.payload.clone()), (done, Value::from("7")));
}

#[test]
fn a_drag_near_the_edge_of_a_list_scrolls_it() {
    let mut rows = String::new();
    for i in 0..30 {
        rows.push_str(&format!(r#"<box id="r{i}" draggable="true" drag-data="text/plain row {i}" style="height: 30; flex-shrink: 0"/>"#));
    }
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&format!(r#"<box><box id="list" on-drop="list" drop-accept="text" style="overflow: scroll; width: 200; height: 200; flex-direction: column">{rows}</box></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(300.0, 300.0);
    let list = ui.find("list").unwrap();
    press(&mut ui, 0.0, 50.0, 50.0);
    move_to(&mut ui, 0.01, 50.0, 100.0);
    assert!(ui.drag_payload().is_some());
    ui.update(300.0, 300.0);
    assert!(!ui.is_animating(), "in the middle: no scrolling");
    // 10 px from the bottom edge
    move_to(&mut ui, 0.02, 50.0, 190.0);
    ui.update(300.0, 300.0);
    assert!(ui.is_animating(), "it scrolls by itself");
    for i in 1..=10 {
        ui.set_time(0.02 + i as f64 * 0.05);
        ui.update(300.0, 300.0);
    }
    let y = ui.scroll_offset(list).1;
    // 3/4 of the full speed (900 px/s) for half a second
    assert!((y - 337.5).abs() < 1.0, "{y}");
    let a = lift(&mut ui, 0.6, 50.0, 190.0);
    assert_eq!(a.iter().find(|a| a.event == "drop").unwrap().payload, Value::from("row 1"));
    ui.update(300.0, 300.0);
    assert!(!ui.is_animating());
}

#[test]
fn drag_preview_names_another_picture_or_none() {
    let mut ui = board();
    let c1 = ui.find("c1").unwrap();
    ui.set(c1, "drag-preview", "none").unwrap();
    ui.update(600.0, 400.0);
    press(&mut ui, 0.0, 50.0, 30.0);
    move_to(&mut ui, 0.1, 240.0, 100.0);
    assert!(ui.drag_payload().is_some() && ui.frame.ghost.is_none(), "no picture");
    lift(&mut ui, 0.2, 240.0, 100.0);
    ui.set(c1, "drag-preview", "bin").unwrap();
    ui.update(600.0, 400.0);
    press(&mut ui, 1.0, 50.0, 30.0);
    move_to(&mut ui, 1.1, 240.0, 100.0);
    let g = ui.frame.ghost.as_ref().unwrap();
    assert_eq!((g.size, g.at), ((100.0, 300.0), (190.0, -50.0)), "the bin's picture, held at its middle");
}

#[cfg(feature = "html-preset")]
#[test]
fn the_html_preset_maps_the_html5_drag_events() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui
        .load_markup(
            r#"<div style="display: flex; gap: 20px">
                 <div id="item" draggable="true" drag-data="text/plain hello" ondragstart="item" ondragend="item" style="width: 100px; height: 50px"></div>
                 <div id="zone" ondragover="zone" ondrop="zone" drop-accept="text" style="width: 100px; height: 50px"></div>
               </div>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 200.0);
    let zone = ui.find("zone").unwrap();
    let r = ui.screen_rect(zone).unwrap();
    press(&mut ui, 0.0, 20.0, 20.0);
    assert_eq!(events(&move_to(&mut ui, 0.1, 30.0, 20.0), "item"), ["drag-start"]);
    let a = move_to(&mut ui, 0.2, r.x + 10.0, r.y + 10.0);
    assert_eq!(events(&a, "zone"), ["drop-enter"]);
    let a = lift(&mut ui, 0.3, r.x + 10.0, r.y + 10.0);
    assert_eq!((events(&a, "zone"), events(&a, "item")), (vec!["drop"], vec!["drag-end"]));
    assert_eq!(a.iter().find(|a| a.event == "drop").unwrap().payload, Value::from("hello"));
}
