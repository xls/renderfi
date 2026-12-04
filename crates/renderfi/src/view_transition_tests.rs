//! View transitions (view_transition.rs), frame by frame: the pictures of
//! the old state, the parts in the top layer, the morph of a named node
//! from its old box to its new one, the fades, CSS that changes them.

use crate::*;
use rf_render::{Cmd, DisplayList};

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

/// `::view-transition-old(name):only-child` (View Transitions 1): an old
/// picture with no new one, a name that is gone. The parts are nodes, so
/// the pseudo-class is matched as on any node.
#[test]
fn only_child_selects_a_picture_without_a_pair() {
    let (mut ui, root, card) = ui_with("::view-transition-old(*):only-child { opacity: 0.25; animation: none } ::view-transition-new(*):not(:only-child) { opacity: 0.75; animation: none }");
    assert!(ui.take_warnings().is_empty());
    let other = ui.add(Some(root), "box", "position: absolute; left: 300; top: 200; width: 20; height: 20; view-transition-name: dot").unwrap();
    at(&mut ui, 0.5);
    ui.start_view_transition(|ui| {
        ui.destroy(other).unwrap();
        ui.set(card, "class", "card open").unwrap();
    });
    at(&mut ui, 1.0);
    let opacity = |ui: &Ui, ty: &str, name: &str| ui.layout(part(ui, ty, name).unwrap()).unwrap().style.paint.opacity;
    // `dot` is gone: its old picture is alone in its pair
    near(opacity(&ui, "view-transition-old", "dot"), 0.25);
    // `card` has both: the rules for an only child do not hold
    near(opacity(&ui, "view-transition-new", "card"), 0.75);
    assert!(opacity(&ui, "view-transition-old", "card") != 0.25);
    assert!(ui.take_warnings().is_empty());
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

// ---- the order of the groups, scale, the cross-fade of a pair -----------------

const CARDS: &str = "
    .page { width: 600; height: 400; background-color: #202020; position: relative; flex-direction: row; gap: 10 }
    .c { width: 100; height: 60; flex-shrink: 0 }
    .a { background-color: #ff0000; view-transition-name: a }
    .b { background-color: #00ff00; view-transition-name: b }
    .k { background-color: #0000ff; view-transition-name: k }
    .open { position: absolute; left: 0; top: 0; width: 600; height: 400; z-index: 1 }
    .plain { background-color: #ffff00 }
    .moved { margin-left: 200 }
    ::view-transition-group(*), ::view-transition-old(*), ::view-transition-new(*) { animation-timing-function: linear }
";

fn cards(extra: &str) -> (Ui, NodeId, [NodeId; 4]) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", CARDS).unwrap();
    ui.set_stylesheet("extra", extra).unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set(root, "class", "page").unwrap();
    let mut n = |class: &str| {
        let c = ui.add(Some(root), "box", "").unwrap();
        ui.set(c, "class", class).unwrap();
        c
    };
    let nodes = [n("c a"), n("c b"), n("c k"), n("c plain")];
    ui.set_root(root).unwrap();
    at(&mut ui, 0.0);
    (ui, root, nodes)
}

/// The names of the groups, in the order they are drawn.
fn group_names(ui: &Ui) -> Vec<String> {
    let atom = ui.context().lookup_atom("view-transition-name").unwrap();
    let ty = ui.context().registry().find(ui.context().lookup_atom("view-transition-group").unwrap()).unwrap();
    let overlay = ui.context().tree().iter().find(|n| n.children.iter().any(|&c| ui.context().node(c).is_some_and(|c| c.ty == ty))).unwrap();
    overlay.children.iter().filter_map(|&c| ui.context().node(c)?.get_set(atom)?.as_str().map(str::to_string)).collect()
}

/// Where the first box of `color` is in the flat display list.
fn first_of(ui: &mut Ui, color: u32) -> Option<usize> {
    ui.display_list().flatten().cmds.iter().position(|c| matches!(c, Cmd::Rect { fill: rf_render::Fill::Solid(f), .. } if f & 0xFF_FFFF == color & 0xFF_FFFF))
}

#[test]
fn the_groups_follow_the_paint_order_of_the_old_state() {
    // in the old state `a` is lifted (z-index): it is drawn last
    let (mut ui, _root, [a, ..]) = cards(".a { z-index: 2 }");
    ui.start_view_transition(|ui| ui.set(a, "class", "c a open").unwrap());
    at(&mut ui, 1.0);
    assert_eq!(group_names(&ui), ["root", "b", "k", "a"]);
    // and so in every frame `a` is drawn over the others
    for t in [1.05, 1.1, 1.2] {
        at(&mut ui, t);
        let (ra, rb, rk) = (first_of(&mut ui, 0xFF0000), first_of(&mut ui, 0x00FF00), first_of(&mut ui, 0x0000FF));
        assert!(ra > rb && ra > rk, "at {t}: a at {ra:?}, b at {rb:?}, k at {rk:?}");
    }
}

#[test]
fn z_index_lifts_a_group() {
    let (mut ui, _root, [a, ..]) = cards(":has(.a.open)::view-transition-group(a) { z-index: 1 }");
    ui.start_view_transition(|ui| ui.set(a, "class", "c a open").unwrap());
    at(&mut ui, 1.0);
    // the order of the old state: a first
    assert_eq!(group_names(&ui), ["root", "a", "b", "k"]);
    for t in [1.05, 1.1, 1.2] {
        at(&mut ui, t);
        let (ra, rb, rk) = (first_of(&mut ui, 0xFF0000), first_of(&mut ui, 0x00FF00), first_of(&mut ui, 0x0000FF));
        assert!(ra > rb && ra > rk, "at {t}: the opening card is drawn last: a at {ra:?}, b at {rb:?}, k at {rk:?}");
    }
}

/// The boxes of `color` in `list`: (x scale, y scale, x), with the
/// transforms around them applied.
fn drawn(list: &DisplayList, color: u32) -> Vec<(f32, f32, f32)> {
    let mut stack = vec![(1.0f32, 1.0f32, 0.0f32)];
    let mut out = Vec::new();
    for c in &list.cmds {
        match c {
            Cmd::PushTransform { transform: m, .. } => {
                let s = *stack.last().unwrap();
                stack.push((s.0 * m[0], s.1 * m[3], s.2 + m[4] * s.0));
            }
            Cmd::PopTransform => drop(stack.pop()),
            Cmd::List { list, offset } => {
                let s = *stack.last().unwrap();
                out.extend(drawn(&list.flatten(), color).into_iter().map(|(a, b, x)| (a * s.0, b * s.1, s.2 + (x + offset.0) * s.0)));
            }
            Cmd::Rect { rect, fill: rf_render::Fill::Solid(f), .. } if f & 0xFF_FFFF == color => {
                let s = *stack.last().unwrap();
                out.push((s.0, s.1, s.2 + rect.x * s.0));
            }
            _ => {}
        }
    }
    out
}

#[test]
fn a_node_without_a_name_never_scales() {
    let (mut ui, _root, [a, _, _, plain]) = cards("");
    let start = ui.layout(plain).unwrap().rect.x;
    ui.start_view_transition(|ui| {
        ui.set(a, "class", "c a open").unwrap();
        ui.set(plain, "class", "c plain moved").unwrap();
    });
    at(&mut ui, 1.0);
    let end = ui.layout(plain).unwrap().rect.x;
    assert_ne!(start, end);
    for t in [1.05, 1.1, 1.2] {
        at(&mut ui, t);
        // the yellow box is in the old picture of the window and in place:
        // both at scale 1, at its old and at its new place
        let seen = drawn(&ui.display_list().clone(), 0xFFFF00);
        assert!(!seen.is_empty(), "at {t}");
        for (sx, sy, x) in seen {
            assert!((sx - 1.0).abs() < 1e-4 && (sy - 1.0).abs() < 1e-4, "at {t}: the yellow box is drawn at scale {sx} x {sy}");
            assert!((x - start).abs() < 0.5 || (x - end).abs() < 0.5, "at {t}: the yellow box is at {x}, not at its old ({start}) or new ({end}) place");
        }
    }
}

#[test]
fn the_pictures_of_a_pair_add_up_to_full_cover() {
    let (mut ui, _root, [a, ..]) = cards("");
    ui.start_view_transition(|ui| ui.set(a, "class", "c a open").unwrap());
    at(&mut ui, 1.0);
    at(&mut ui, 1.125);
    // half way: new at 0.5 over old at 0.5 / (1 - 0.5) = 1
    let layers: Vec<f32> = ui
        .display_list()
        .cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::PushLayer(l) if l.cache.is_some() && l.bounds.width == 100.0 => Some(l.opacity),
            _ => None,
        })
        .collect();
    // (the old pictures of a, b and k; b and k do not change, and so look the same all the time)
    assert_eq!(layers.len(), 3, "{layers:?}");
    assert!(layers.iter().all(|o| (o - 1.0).abs() < 0.01), "{layers:?}");
    assert!((crate::view_transition::old_opacity(0.25, 0.75) - 1.0).abs() < 1e-6);
    assert!((crate::view_transition::old_opacity(0.4, 0.2) - 0.5).abs() < 1e-6);
}
