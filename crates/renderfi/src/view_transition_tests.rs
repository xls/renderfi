//! View transitions (view_transition.rs), frame by frame: the pictures of
//! the old state, the parts in the top layer, the morph of a named node
//! from its old box to its new one, the fades, CSS that changes them.

use crate::*;
use rf_render::Cmd;

const CSS: &str = "
    .page { width: 400; height: 300; background-color: #202020; position: relative }
    .card { position: absolute; left: 10; top: 10; width: 40; height: 30; background-color: #ff0000; view-transition-name: card }
    .card.open { left: 100; top: 50; width: 200; height: 100 }
    .linear::view-transition-group(*) { animation-timing-function: linear }
";

fn ui_with(extra: &str) -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", CSS).unwrap();
    ui.set_stylesheet("extra", extra).unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set(root, "class", "page").unwrap();
    let card = ui.add(Some(root), "box", "").unwrap();
    ui.set(card, "class", "card").unwrap();
    ui.set_root(root).unwrap();
    at(&mut ui, 0.0);
    (ui, root, card)
}

fn at(ui: &mut Ui, t: f64) {
    ui.set_time(t);
    ui.update(400.0, 300.0);
}

/// The first node of the type `ty` (a part of the transition).
fn part(ui: &Ui, ty: &str, name: &str) -> Option<NodeId> {
    let atom = ui.context().lookup_atom("view-transition-name")?;
    let t = ui.context().registry().find(ui.context().lookup_atom(ty)?)?;
    ui.context().tree().iter().find(|n| n.ty == t && n.get_set(atom).and_then(Value::as_str) == Some(name)).map(|n| n.id)
}

/// Where the group of `name` is drawn: x, y, width, height.
fn group_box(ui: &Ui, name: &str) -> [f32; 4] {
    let g = part(ui, "view-transition-group", name).unwrap_or_else(|| panic!("a group; nodes: {:?}", ui.context().tree().iter().map(|n| (n.id, n.ty, n.parent)).collect::<Vec<_>>()));
    let l = ui.layout(g).unwrap();
    let m = l.style.paint.transform.as_ref().map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |t| t.matrix([0.0, 0.0, l.rect.width, l.rect.height]));
    [l.rect.x + m[4], l.rect.y + m[5], l.rect.width, l.rect.height]
}

#[track_caller]
fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.05, "got {got}, want {want}");
}

#[test]
fn a_named_node_morphs_from_its_old_box_to_the_new_one() {
    let (mut ui, root, card) = ui_with("");
    ui.set(root, "class", "page linear").unwrap();
    at(&mut ui, 0.5);
    ui.start_view_transition(|ui| ui.set(card, "class", "card open").unwrap());
    assert!(ui.view_transition_active());
    at(&mut ui, 1.0);
    assert!(ui.view_transition_active(), "{:?}", ui.take_warnings());
    // the card has its new place at once; its group starts at the old box
    assert_eq!(ui.layout(card).unwrap().rect.width, 200.0);
    let [x, y, w, h] = group_box(&ui, "card");
    near(x, 10.0);
    near(y, 10.0);
    near(w, 40.0);
    near(h, 30.0);
    // half way (0.25 s, linear)
    at(&mut ui, 1.125);
    assert!(ui.view_transition_active(), "ended early");
    let [x, y, w, h] = group_box(&ui, "card");
    near(x, 55.0);
    near(y, 30.0);
    near(w, 120.0);
    near(h, 65.0);
    // the old picture fades out, the new one fades in, with the group's time
    let old = part(&ui, "view-transition-old", "card").unwrap();
    let new = part(&ui, "view-transition-new", "card").unwrap();
    near(ui.layout(old).unwrap().style.paint.opacity, 0.5);
    near(ui.layout(new).unwrap().style.paint.opacity, 0.5);
    // the pictures keep their shapes: as wide as the group
    near(ui.layout(new).unwrap().rect.width, 120.0);
    near(ui.layout(new).unwrap().rect.height, 60.0);
    assert!(ui.is_animating());
    at(&mut ui, 1.2475);
    let [x, y, w, h] = group_box(&ui, "card");
    near(x, 99.1);
    near(y, 49.6);
    near(w, 198.4);
    near(h, 99.3);
    // over: the parts go
    at(&mut ui, 1.25);
    assert!(part(&ui, "view-transition-group", "card").is_none());
    assert!(!ui.view_transition_active());
    assert!(!ui.is_animating());
}

#[test]
fn the_parts_draw_the_pictures_and_the_named_node_is_not_drawn_in_place() {
    let (mut ui, _root, card) = ui_with("");
    let count_red = |ui: &mut Ui| ui.display_list().flatten().cmds.iter().filter(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(0xFFFF_0000), .. })).count();
    assert_eq!(count_red(&mut ui), 1);
    ui.start_view_transition(|ui| ui.set(card, "class", "card open").unwrap());
    at(&mut ui, 1.0);
    at(&mut ui, 1.1);
    // two pictures of the card (old and new) and no card in place
    assert_eq!(count_red(&mut ui), 2);
    // the old pictures are layers with a cache key: a GPU keeps their textures
    let cached = ui.display_list().cmds.iter().filter(|c| matches!(c, Cmd::PushLayer(l) if l.cache.is_some())).count();
    assert!(cached >= 2, "the card's old picture and the old window: {cached}");
    at(&mut ui, 2.0);
    at(&mut ui, 2.1);
    assert_eq!(count_red(&mut ui), 1, "the card in place again");
}

#[test]
fn css_changes_the_time_and_the_animations_of_the_parts() {
    let (mut ui, _root, card) = ui_with(
        "::view-transition-group(card) { animation-duration: 1s; animation-timing-function: linear }
         ::view-transition-old(*), ::view-transition-new(root) { animation: none }",
    );
    ui.start_view_transition(|ui| ui.set(card, "class", "card open").unwrap());
    at(&mut ui, 1.0);
    at(&mut ui, 1.5);
    let [x, ..] = group_box(&ui, "card");
    near(x, 55.0);
    // the old pictures do not fade: no animation
    let old = part(&ui, "view-transition-old", "card").unwrap();
    near(ui.layout(old).unwrap().style.paint.opacity, 1.0);
    at(&mut ui, 2.0);
    at(&mut ui, 2.1);
    assert!(!ui.view_transition_active());
}

#[test]
fn the_window_cross_fades_and_new_and_gone_names_fade() {
    let (mut ui, root, card) = ui_with(".linear::view-transition-old(*), .linear::view-transition-new(*) { animation-timing-function: linear }");
    let other = ui.add(Some(root), "box", "position: absolute; left: 300; top: 200; width: 20; height: 20; view-transition-name: dot").unwrap();
    at(&mut ui, 0.5);
    ui.start_view_transition(|ui| {
        ui.destroy(other).unwrap();
        ui.set(root, "background-color", "#0000ff").unwrap();
        ui.set(card, "view-transition-name", "badge").unwrap();
    });
    at(&mut ui, 1.0);
    // root: the old window fades out over the new one
    assert!(part(&ui, "view-transition-old", "root").is_some());
    // `dot` is gone: only its old picture; `card` was renamed: the old name only old, the new only new
    assert!(part(&ui, "view-transition-old", "dot").is_some() && part(&ui, "view-transition-new", "dot").is_none());
    assert!(part(&ui, "view-transition-old", "card").is_some() && part(&ui, "view-transition-new", "card").is_none());
    assert!(part(&ui, "view-transition-new", "badge").is_some() && part(&ui, "view-transition-old", "badge").is_none());
    // a group with one side stays where that side is
    let [x, y, ..] = group_box(&ui, "dot");
    near(x, 300.0);
    near(y, 200.0);
}

#[test]
fn reduced_motion_shows_the_change_at_once() {
    let (mut ui, _root, card) = ui_with("");
    ui.set_reduced_motion(true);
    at(&mut ui, 0.5);
    ui.start_view_transition(|ui| ui.set(card, "class", "card open").unwrap());
    assert!(!ui.view_transition_active());
    at(&mut ui, 1.0);
    assert!(part(&ui, "view-transition-group", "card").is_none());
}

#[test]
fn a_transition_can_be_skipped_and_a_new_one_ends_the_old() {
    let (mut ui, _root, card) = ui_with("");
    ui.start_view_transition(|ui| ui.set(card, "class", "card open").unwrap());
    at(&mut ui, 1.0);
    assert!(part(&ui, "view-transition-group", "card").is_some());
    // a second one: the first ends, the pictures are taken anew
    ui.start_view_transition(|ui| ui.set(card, "class", "card").unwrap());
    at(&mut ui, 1.05);
    let [x, ..] = group_box(&ui, "card");
    near(x, 100.0);
    assert!(ui.skip_view_transition());
    at(&mut ui, 1.1);
    assert!(part(&ui, "view-transition-group", "card").is_none());
    assert!(!ui.skip_view_transition());
}
