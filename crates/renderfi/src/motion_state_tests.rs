//! Motion between states: `@starting-style` (a node that appears starts
//! its transitions from there) and `transition-behavior: allow-discrete`
//! (a node that is hidden keeps showing until its transition ends), frame
//! by frame.

use crate::*;

fn ui_with(css: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("motion", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    (ui, root)
}

fn at(ui: &mut Ui, t: f64) {
    ui.set_time(t);
    ui.update(400.0, 300.0);
}

fn add(ui: &mut Ui, parent: NodeId, class: &str) -> NodeId {
    let n = ui.add(Some(parent), "box", "width: 40; height: 20").unwrap();
    ui.set(n, "class", class).unwrap();
    n
}

fn opacity(ui: &Ui, n: NodeId) -> f32 {
    ui.layout(n).map_or(f32::NAN, |l| l.style.paint.opacity)
}

fn display(ui: &Ui, n: NodeId) -> rf_layout::Display {
    ui.frame.styled(n).map(|l| l.style.layout.display).expect("styled")
}

#[track_caller]
fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 1e-3, "got {got}, want {want}");
}

const POP: &str = "
    .pop { opacity: 1; transition: opacity 100ms linear }
    @starting-style { .pop { opacity: 0 } }
";

#[test]
fn a_new_node_starts_from_its_starting_style() {
    let (mut ui, root) = ui_with(POP);
    at(&mut ui, 0.0);
    let n = add(&mut ui, root, "pop");
    at(&mut ui, 1.0);
    near(opacity(&ui, n), 0.0);
    assert!(ui.is_animating());
    at(&mut ui, 1.05);
    near(opacity(&ui, n), 0.5);
    at(&mut ui, 1.1);
    near(opacity(&ui, n), 1.0);
    assert!(!ui.is_animating());
    // styled again (a sheet changes): it does not appear again
    ui.set_stylesheet("more", ".x { color: red }").unwrap();
    at(&mut ui, 2.0);
    near(opacity(&ui, n), 1.0);
    assert!(!ui.is_animating());
}

#[test]
fn a_node_that_was_there_does_not_use_its_starting_style() {
    let (mut ui, root) = ui_with(POP);
    let n = add(&mut ui, root, "other");
    at(&mut ui, 0.0);
    // the class comes later: the node was shown before, so no starting style
    ui.set(n, "class", "pop").unwrap();
    at(&mut ui, 1.0);
    near(opacity(&ui, n), 1.0);
    assert!(!ui.is_animating());
}

#[test]
fn starting_style_nested_in_a_rule() {
    let (mut ui, root) = ui_with(
        ".card { transform: translate(0px, 0px); transition: transform 100ms linear;
                 @starting-style { transform: translate(0px, 40px) } }",
    );
    at(&mut ui, 0.0);
    let n = add(&mut ui, root, "card");
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    let t = ui.layout(n).unwrap().style.paint.transform.clone().expect("a transform");
    near(t.matrix([0.0, 0.0, 40.0, 20.0])[5], 20.0);
}

#[test]
fn a_node_shown_again_starts_from_its_starting_style() {
    let (mut ui, root) = ui_with(
        ".panel { opacity: 1; transition: opacity 100ms linear }
         .panel.closed { display: none }
         @starting-style { .panel { opacity: 0 } }",
    );
    let n = add(&mut ui, root, "panel closed");
    let kid = add(&mut ui, n, "panel");
    at(&mut ui, 0.0);
    ui.set(n, "class", "panel").unwrap();
    at(&mut ui, 1.0);
    near(opacity(&ui, n), 0.0);
    // the node inside appears too: it was not shown while its parent was hidden
    near(opacity(&ui, kid), 0.0);
    at(&mut ui, 1.05);
    near(opacity(&ui, n), 0.5);
    near(opacity(&ui, kid), 0.5);
    at(&mut ui, 1.2);
    near(opacity(&ui, n), 1.0);
}

const EXIT: &str = "
    .panel { opacity: 1; transition: opacity 100ms linear, display 100ms allow-discrete }
    .panel.closed { display: none; opacity: 0 }
    @starting-style { .panel { opacity: 0 } }
    .plain { opacity: 1; transition: opacity 100ms linear }
    .plain.closed { display: none; opacity: 0 }
";

#[test]
fn allow_discrete_keeps_a_hidden_node_until_its_transition_ends() {
    let (mut ui, root) = ui_with(EXIT);
    let n = add(&mut ui, root, "panel");
    let next = add(&mut ui, root, "other");
    at(&mut ui, 0.0);
    ui.set(n, "class", "panel closed").unwrap();
    at(&mut ui, 1.0);
    assert_ne!(display(&ui, n), rf_layout::Display::None, "it shows while it fades");
    assert_eq!(ui.layout(next).unwrap().rect.y, 20.0, "and keeps its place");
    at(&mut ui, 1.05);
    near(opacity(&ui, n), 0.5);
    assert_ne!(display(&ui, n), rf_layout::Display::None);
    at(&mut ui, 1.1);
    assert_eq!(display(&ui, n), rf_layout::Display::None, "at the end it goes");
    assert_eq!(ui.layout(next).unwrap().rect.y, 0.0);
    assert!(!ui.is_animating());
}

#[test]
fn a_node_opened_again_while_it_leaves_turns_back() {
    let (mut ui, root) = ui_with(EXIT);
    let n = add(&mut ui, root, "panel");
    at(&mut ui, 0.0);
    ui.set(n, "class", "panel closed").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    near(opacity(&ui, n), 0.5);
    // shown again during the exit: from where it is, not from its starting style
    ui.set(n, "class", "panel").unwrap();
    at(&mut ui, 1.05);
    near(opacity(&ui, n), 0.5);
    at(&mut ui, 1.2);
    near(opacity(&ui, n), 1.0);
    assert_ne!(display(&ui, n), rf_layout::Display::None);
}

#[test]
fn without_allow_discrete_a_hidden_node_goes_at_once() {
    let (mut ui, root) = ui_with(EXIT);
    let n = add(&mut ui, root, "plain");
    at(&mut ui, 0.0);
    ui.set(n, "class", "plain closed").unwrap();
    at(&mut ui, 1.0);
    assert_eq!(display(&ui, n), rf_layout::Display::None);
}

#[test]
fn overlay_keeps_a_node_in_the_top_layer_until_its_transition_ends() {
    let (mut ui, root) = ui_with(
        ".pop { opacity: 0; transition: opacity 100ms linear, overlay 100ms allow-discrete }
         .pop.open { opacity: 1; top-layer: true }",
    );
    let n = add(&mut ui, root, "pop open");
    at(&mut ui, 0.0);
    assert!(ui.in_top_layer(n));
    ui.set(n, "class", "pop").unwrap();
    at(&mut ui, 1.0);
    assert!(ui.in_top_layer(n), "it stays above everything while it fades");
    at(&mut ui, 1.05);
    assert!(ui.in_top_layer(n));
    at(&mut ui, 1.1);
    assert!(!ui.in_top_layer(n));
}

// ---- a keyed list like Framer Motion's `layout` with AnimatePresence ----------

/// Where a box of the list is drawn: its top in the display list (the
/// layout puts it at its new place at once; a glide draws it elsewhere).
fn drawn_top(ui: &mut Ui, color: u32) -> Option<f32> {
    ui.display_list().flatten().cmds.iter().find_map(|c| match c {
        // (the color without its alpha: a box that fades has less)
        rf_render::Cmd::Rect { rect, fill: rf_render::Fill::Solid(f), .. } if *f & 0xFF_FFFF == color & 0xFF_FFFF && *f >> 24 != 0 => Some(rect.y),
        _ => None,
    })
}

#[test]
fn a_keyed_list_glides_on_reorder_insert_and_remove() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "motion",
        ".row { width: 100; height: 20; flex-shrink: 0; opacity: 1; transition: layout 100ms linear, opacity 100ms linear }
         .row:exiting { position: absolute; opacity: 0 }
         @starting-style { .row { opacity: 0 } }",
    )
    .unwrap();
    let root = ui
        .load_markup(r#"<box style="flex-direction: column; width: 100; height: 200"><repeat each={rows} style="flex-direction: column"><box class="row" background-color={item.color}/></repeat></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let rows = |keys: &[(&str, &str)]| keys.iter().map(|(k, c)| Row::new(*k).with("color", *c)).collect::<Vec<_>>();
    let (red, green, blue, white) = (("r", "#ff0000"), ("g", "#00ff00"), ("b", "#0000ff"), ("w", "#ffffff"));
    let (r, g, b, w) = (0xFFFF_0000u32, 0xFF00_FF00u32, 0xFF00_00FFu32, 0xFFFF_FFFFu32);
    ui.set_list("rows", rows(&[red, green, blue]));
    at(&mut ui, 0.0);
    at(&mut ui, 1.0);
    assert_eq!((drawn_top(&mut ui, r), drawn_top(&mut ui, g), drawn_top(&mut ui, b)), (Some(0.0), Some(20.0), Some(40.0)));
    // blue to the top, green leaves, white comes in at the end
    ui.set_list("rows", rows(&[blue, red, white]));
    at(&mut ui, 2.0);
    // the rows that stay start where they were; green stays drawn where it was
    assert_eq!(drawn_top(&mut ui, b), Some(40.0));
    assert_eq!(drawn_top(&mut ui, r), Some(0.0));
    assert_eq!(drawn_top(&mut ui, g), Some(20.0), "{}", ui.dump_tree());
    at(&mut ui, 2.05);
    // half way: blue glides up, red down; green fades; white fades in at its place
    assert_eq!(drawn_top(&mut ui, b), Some(20.0));
    assert_eq!(drawn_top(&mut ui, r), Some(10.0));
    let green_row = ui.context().tree().iter().map(|n| n.id).find(|&n| ui.layout(n).is_some_and(|l| l.style.paint.background == g)).unwrap();
    near(opacity(&ui, green_row), 0.5);
    assert_eq!(drawn_top(&mut ui, w), Some(40.0));
    at(&mut ui, 2.1);
    at(&mut ui, 2.2);
    assert_eq!((drawn_top(&mut ui, b), drawn_top(&mut ui, r), drawn_top(&mut ui, w), drawn_top(&mut ui, g)), (Some(0.0), Some(20.0), Some(40.0), None));
}

#[test]
fn the_children_of_show_come_and_leave_with_their_motion() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("motion", LEAVE).unwrap();
    ui.set_stylesheet("enter", "@starting-style { .item { opacity: 0 } }").unwrap();
    ui.set_data("open", true);
    let root = ui.load_markup(r#"<box style="flex-direction: column"><show when={open}><box class="item" style="height: 10"/></show></box>"#).unwrap();
    ui.set_root(root).unwrap();
    at(&mut ui, 0.0);
    let show = ui.context().node(root).unwrap().children[0];
    let item = ui.context().node(show).unwrap().children[0];
    near(opacity(&ui, item), 0.0);
    at(&mut ui, 0.05);
    near(opacity(&ui, item), 0.5);
    at(&mut ui, 0.2);
    ui.set_data("open", false);
    at(&mut ui, 1.0);
    assert!(ui.context().node(item).is_some() && ui.leaving(item), "it leaves with its motion");
    at(&mut ui, 1.05);
    near(opacity(&ui, item), 0.5);
    at(&mut ui, 1.1);
    assert!(ui.context().node(item).is_none());
}

// ---- random changes: incremental against full ----------------------------------

/// Motion on the classes of the random tests: starting styles, holds of
/// `display` and `overlay`, and exits. The clock moves too.
const RANDOM_MOTION: &str = "
    .grow, .wide, .fixed { opacity: 1; transition: opacity 100ms, display 100ms allow-discrete, overlay 100ms allow-discrete }
    .grow.hide, .wide.hide { opacity: 0.5 }
    .wide.over { top-layer: true }
    .grow:exiting, .fixed:exiting { opacity: 0; position: absolute }
    .wide:exiting { animation: out 150ms forwards }
    @keyframes out { to { opacity: 0 } }
    @starting-style { .grow, .wide { opacity: 0.25 } .fixed { opacity: 0 } }
";

#[test]
fn random_motion_matches_a_full_update() {
    use crate::incremental_tests::{assert_same_with, change, new_ui};
    let mut r = rf_util::Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0x5EED_0FA1));
    let cases = rf_util::env::number("RF_CASES").unwrap_or(60);
    let mut exits = 0;
    for case in 0..cases {
        let mk = || {
            let mut ui = new_ui();
            ui.set_stylesheet("motion", RANDOM_MOTION).unwrap();
            ui
        };
        let (mut inc, mut full) = (mk(), mk());
        let mut size = (480.0, 600.0);
        let mut now = 0.0;
        let mut steps = Vec::new();
        for round in 0..60 {
            for _ in 0..1 + r.below(4) {
                steps.extend(change(&mut r, &mut [&mut inc, &mut full], &mut size).map(|op| format!("{op:?}")));
            }
            if r.one_in(3) {
                now += *r.pick(&[0.016, 0.05, 0.12]);
                inc.set_time(now);
                full.set_time(now);
                steps.push(format!("time {now}"));
            }
            steps.push("update".into());
            inc.update(size.0, size.1);
            full.frame.invalidate();
            full.update(size.0, size.1);
            exits += !inc.exits.is_empty() as u32;
            let same = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| assert_same_with(&mut inc, &mut full, &format!("case {case}, round {round}"), true)));
            if let Err(e) = same {
                let message = e.downcast_ref::<String>().cloned().unwrap_or_default();
                panic!("{}\nthe steps:\n{}", &message[..message.len().min(600)], steps.join("\n"));
            }
        }
    }
    if cases >= 60 {
        assert!(exits > 20, "nodes must leave with an exit motion often ({exits})");
    }
}

/// A node that fades in under `visibility: hidden` sleeps with an old
/// opacity: the incremental update may draw nothing of it (at opacity 0),
/// while the full update styles it for now and opens its clip, with
/// nothing in it. A clip with nothing in it is never in the list, so both
/// lists are the same. (Random test `random_motion_matches_a_full_update`,
/// seed 11.)
#[test]
fn a_hidden_node_fading_in_draws_no_empty_clip() {
    let css = "
        .fade { opacity: 0; transition: opacity 100ms }
        .clip { overflow: hidden; width: 40; height: 40 }
        .hide { visibility: hidden; opacity: 1 }
    ";
    let (mut inc, root) = ui_with(css);
    let (mut full, _) = ui_with(css);
    for t in [0.0, 0.016, 0.05, 0.2] {
        for ui in [&mut inc, &mut full] {
            if t == 0.0 {
                let n = add(ui, root, "fade clip");
                ui.add(Some(n), "box", "width: 10; height: 10; background-color: #ff0000").unwrap();
            } else if t == 0.016 {
                // hidden as it starts to fade in: it sleeps
                let n = ui.context().node(root).unwrap().children[0];
                ui.set(n, "class", "fade clip hide").unwrap();
            }
        }
        inc.set_time(t);
        full.set_time(t);
        inc.update(400.0, 300.0);
        full.frame.invalidate();
        full.update(400.0, 300.0);
        crate::incremental_tests::assert_same_with(&mut inc, &mut full, &format!("at {t}"), true);
        let list = full.display_list().flatten();
        assert!(!list.cmds.iter().any(|c| matches!(c, rf_render::Cmd::PushClip { .. })), "at {t}: {:?}", list.cmds);
    }
}

// ---- nodes that leave: `Ui::remove` and `:exiting` ----------------------------

const LEAVE: &str = "
    .item { opacity: 1; transition: opacity 100ms linear }
    .item:exiting { opacity: 0 }
    .spin:exiting { animation: shrink 200ms linear forwards }
    @keyframes shrink { to { width: 0 } }
";

#[test]
fn a_removed_node_stays_until_its_exit_transition_ends() {
    let (mut ui, root) = ui_with(LEAVE);
    let a = add(&mut ui, root, "item");
    let b = add(&mut ui, root, "item");
    at(&mut ui, 0.0);
    ui.remove(a).unwrap();
    assert!(ui.leaving(a) && ui.context().node(a).is_some(), "kept while it leaves");
    at(&mut ui, 1.0);
    near(opacity(&ui, a), 1.0);
    assert_eq!(ui.layout(b).unwrap().rect.y, 20.0, "it keeps its place");
    assert!(ui.is_animating());
    at(&mut ui, 1.05);
    near(opacity(&ui, a), 0.5);
    assert!(ui.is_inert(a), "it takes no input");
    at(&mut ui, 1.09);
    near(opacity(&ui, a), 0.1);
    // the transition is over: the next update takes it away first
    at(&mut ui, 1.1);
    assert!(ui.context().node(a).is_none(), "gone");
    assert_eq!(ui.layout(b).unwrap().rect.y, 0.0);
    assert!(!ui.is_animating());
}

#[test]
fn a_removed_node_without_exit_rules_goes_at_once() {
    let (mut ui, root) = ui_with(LEAVE);
    let a = add(&mut ui, root, "other");
    at(&mut ui, 0.0);
    ui.remove(a).unwrap();
    assert!(ui.context().node(a).is_none());
    // no `:exiting` in the sheets at all: the same
    let (mut ui, root) = ui_with(POP);
    let a = add(&mut ui, root, "pop");
    at(&mut ui, 0.0);
    ui.remove(a).unwrap();
    assert!(ui.context().node(a).is_none());
}

#[test]
fn an_exit_animation_keeps_the_node_until_it_ends() {
    let (mut ui, root) = ui_with(LEAVE);
    let a = add(&mut ui, root, "spin");
    at(&mut ui, 0.0);
    ui.remove(a).unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.1);
    near(ui.layout(a).unwrap().rect.width, 20.0);
    assert!(ui.context().node(a).is_some());
    at(&mut ui, 1.25);
    assert!(ui.context().node(a).is_none());
}

#[test]
fn rows_of_a_list_leave_with_their_exit_motion() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("motion", LEAVE).unwrap();
    let root = ui
        .load_markup(r#"<box style="flex-direction: column"><repeat each={rows} style="flex-direction: column"><box class="item" style="height: 10"/></repeat></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let rows = |keys: &[&str]| keys.iter().map(|k| Row::new(*k)).collect::<Vec<_>>();
    ui.set_list("rows", rows(&["a", "b", "c"]));
    at(&mut ui, 0.0);
    let list = ui.context().node(root).unwrap().children[0];
    let kids = ui.context().node(list).unwrap().children.clone();
    ui.set_list("rows", rows(&["c", "a"]));
    at(&mut ui, 0.5);
    // b leaves where it was: before c, the row after it, which moved
    let now = ui.context().node(list).unwrap().children.clone();
    assert_eq!(now, vec![kids[1], kids[2], kids[0]], "b stays before c");
    at(&mut ui, 1.0);
    at(&mut ui, 1.1);
    at(&mut ui, 1.2);
    assert_eq!(ui.context().node(list).unwrap().children, vec![kids[2], kids[0]]);
}

/// A step of a hand-written run with motion: a change, a new time, or an
/// update of both UIs and the check that they agree.
enum MotionStep {
    Op(crate::incremental_tests::Op),
    Time(f64),
    Update,
}

/// Make `steps` in two UIs with [`RANDOM_MOTION`], one updated as it
/// changes, one fully at each update; they must agree after each update.
#[track_caller]
fn same_as_full_with_motion(steps: &[MotionStep]) {
    use crate::incremental_tests::{apply, assert_same_with, new_ui};
    let mk = || {
        let mut ui = new_ui();
        ui.set_stylesheet("motion", RANDOM_MOTION).unwrap();
        ui
    };
    let (mut inc, mut full) = (mk(), mk());
    let root = inc.context().root().unwrap();
    let (mut a, mut b) = (std::collections::HashMap::from([(root, root)]), std::collections::HashMap::from([(root, root)]));
    let mut size = (480.0, 600.0);
    for (i, s) in steps.iter().enumerate() {
        match s {
            MotionStep::Op(op) => {
                let start = size;
                apply(op, &mut inc, &mut size, Some(&mut a));
                size = start;
                apply(op, &mut full, &mut size, Some(&mut b));
            }
            MotionStep::Time(t) => {
                inc.set_time(*t);
                full.set_time(*t);
            }
            MotionStep::Update => {
                inc.update(size.0, size.1);
                full.frame.invalidate();
                full.update(size.0, size.1);
                assert_same_with(&mut inc, &mut full, &format!("step {i}"), true);
            }
        }
    }
}

/// A node that fades in (a starting style) out of its parent's clip
/// sleeps with its old opacity. When the parent becomes a layer (it gets
/// `opacity: 0.8` on focus), the layer recorded its whole subtree, so the
/// sleeping node was drawn with the old opacity, where a full update draws
/// it with the new one. Out of the clip it was never seen: a layer now
/// leaves out what is outside its own clip, as the list does without a
/// layer. (Random test `random_motion_matches_a_full_update`, seed 9.)
#[test]
fn a_new_layer_leaves_out_what_its_clip_hides() {
    use crate::incremental_tests::Op;
    let node = |i: u32| NodeId::new(i - 1, 1);
    let add = |parent: u32, kind: &'static str, class: &'static str, word: &'static str, made: u32| MotionStep::Op(Op::Add { parent: node(parent), at: 7, kind, class, word, made: node(made) });
    same_as_full_with_motion(&[
        add(1, "tagged", "subr", "render", 2),
        MotionStep::Op(Op::Toggle(node(1), "cqs")),
        add(2, "box", "cqs", "render", 3),
        add(3, "input", "reg", "fi ffl 0123", 4),
        add(3, "box", "grow", "ok 😀 done", 5),
        MotionStep::Op(Op::Style(node(3), "overflow-x: hidden".into())),
        add(5, "text", "wide", "fi ffl 0123", 6),
        MotionStep::Update,
        MotionStep::Time(0.934),
        MotionStep::Op(Op::Focus(Some(node(3)))),
        MotionStep::Update,
    ]);
}
