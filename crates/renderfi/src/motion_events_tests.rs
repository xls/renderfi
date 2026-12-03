//! Tests of the animation and transition events (motion_events.rs,
//! animate/events.rs).

use crate::{Action, Ui};

const KEYFRAMES: &str = "@keyframes fadeIn { from { opacity: 0 } to { opacity: 1 } }
    @keyframes pulse { from { opacity: 1 } 50% { opacity: 0.5 } to { opacity: 1 } }";

fn ui_with(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

/// Move the clock to `t`, update, and take the actions.
fn at(ui: &mut Ui, t: f64) -> Vec<Action> {
    ui.set_time(t);
    ui.update(400.0, 300.0);
    ui.take_actions()
}

/// The actions from `from` to `to` in steps of 50 ms: (event, payload, elapsed).
fn run(ui: &mut Ui, from: f64, to: f64) -> Vec<(&'static str, String, f32)> {
    let mut out = Vec::new();
    let mut k = 0;
    loop {
        let t = from + k as f64 * 0.05;
        if t > to + 1e-9 {
            return out;
        }
        out.extend(at(ui, t).iter().map(|a| (a.event, a.payload.as_str().unwrap_or_default().to_string(), (a.dx * 1000.0).round() / 1000.0)));
        k += 1;
    }
}

fn ev(event: &'static str, name: &str, elapsed: f32) -> (&'static str, String, f32) {
    (event, name.to_string(), elapsed)
}

#[test]
fn a_keyframe_animation_starts_and_ends_once_with_its_name_and_time() {
    let mut ui = ui_with(&format!(
        r#"<box on-animationstart="began" on-animationend="ended" style="width: 400; height: 300">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: fadeIn 0.5s linear 0.1s }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    let a = ui.find("a").unwrap();
    assert!(at(&mut ui, 0.05).is_empty(), "in the delay: nothing");
    let start = at(&mut ui, 0.2);
    assert_eq!(start.len(), 1);
    assert_eq!((start[0].event, &*start[0].name, start[0].payload.as_str(), start[0].dx), ("animationstart", "began", Some("fadeIn"), 0.0));
    // (the handler is on the root: the event bubbles to it, its target is the node that animates)
    assert_eq!((start[0].node, start[0].target), (ui.ctx.root().unwrap(), a));
    assert!(at(&mut ui, 0.4).is_empty());
    let end = at(&mut ui, 0.65);
    assert_eq!(end.len(), 1, "{end:?}");
    assert_eq!((end[0].event, &*end[0].name, end[0].payload.as_str(), end[0].dx), ("animationend", "ended", Some("fadeIn"), 0.5));
    assert!(run(&mut ui, 0.7, 2.0).is_empty(), "once");
}

#[test]
fn three_iterations_send_two_iteration_events_and_one_end() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: pulse 0.2s linear 3 }}</style>
          <box id="a" class="a" on-animationstart="a" on-animationiteration="a" on-animationend="a"/>
        </box>"#
    ));
    // (it started at 0: its start is due in the first update after)
    let got = run(&mut ui, 0.0, 1.0);
    assert_eq!(got, vec![ev("animationstart", "pulse", 0.0), ev("animationiteration", "pulse", 0.2), ev("animationiteration", "pulse", 0.4), ev("animationend", "pulse", 0.6)]);
}

#[test]
fn a_transition_sends_run_start_and_end_with_the_property_name() {
    let mut ui = ui_with(
        r#"<box style="width: 400; height: 300" on-transitionrun="t" on-transitionstart="t" on-transitionend="t" on-transitioncancel="t">
          <style>.t { width: 50; height: 50; transition: width 0.3s linear 0.1s } .t.wide { width: 150 }</style>
          <box id="t" class="t"/>
        </box>"#,
    );
    let t = ui.find("t").unwrap();
    ui.set_class(t, "wide", true).unwrap();
    let got = run(&mut ui, 0.0, 1.0);
    assert_eq!(got, vec![ev("transitionrun", "width", 0.0), ev("transitionstart", "width", 0.0), ev("transitionend", "width", 0.3)]);
    // a new value in the middle: the running one is cancelled, a new one runs
    ui.set_class(t, "wide", false).unwrap();
    let got = run(&mut ui, 1.0, 1.2);
    ui.set_class(t, "wide", true).unwrap();
    let got2 = run(&mut ui, 1.25, 2.0);
    assert_eq!(got, vec![ev("transitionrun", "width", 0.0), ev("transitionstart", "width", 0.0)]);
    assert_eq!(got2[0], ev("transitioncancel", "width", 0.15));
    assert_eq!(got2[1].0, "transitionrun");
    assert_eq!(got2.last().unwrap().0, "transitionend");
}

#[test]
fn removing_the_class_cancels_the_animation() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationcancel="gone" on-animationend="ended">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50 }} .a.go {{ animation: fadeIn 1s linear }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    let a = ui.find("a").unwrap();
    ui.set_class(a, "go", true).unwrap();
    assert!(run(&mut ui, 0.0, 0.4).is_empty());
    ui.set_class(a, "go", false).unwrap();
    let got = at(&mut ui, 0.4);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].event, got[0].payload.as_str(), got[0].dx, got[0].target), ("animationcancel", Some("fadeIn"), 0.4, a));
    assert!(run(&mut ui, 0.45, 2.0).is_empty(), "no end after a cancel");
}

#[test]
fn display_none_cancels_and_showing_again_starts_anew() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationstart="a" on-animationcancel="a" on-animationend="a">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: fadeIn 1s linear }} .hide {{ display: none }}</style>
          <box id="p"><box id="a" class="a"/></box>
          <box id="b" class="a"/>
        </box>"#
    ));
    let (p, a, b) = (ui.find("p").unwrap(), ui.find("a").unwrap(), ui.find("b").unwrap());
    let got = at(&mut ui, 0.1);
    assert_eq!(got.iter().filter(|x| x.event == "animationstart").count(), 2);
    // the node itself, and the node above the other one
    ui.set_class(b, "hide", true).unwrap();
    ui.set_class(p, "hide", true).unwrap();
    let got = at(&mut ui, 0.3);
    let cancels: Vec<_> = got.iter().filter(|x| x.event == "animationcancel").map(|x| (x.target, (x.dx * 100.0).round() / 100.0)).collect();
    assert_eq!(cancels.len(), 2, "{got:?}");
    assert!(cancels.contains(&(a, 0.3)) && cancels.contains(&(b, 0.3)), "{cancels:?}");
    assert!(run(&mut ui, 0.35, 1.5).is_empty(), "hidden: no end");
    // as on the web, they start again from the beginning
    ui.set_class(b, "hide", false).unwrap();
    ui.set_class(p, "hide", false).unwrap();
    let got = run(&mut ui, 1.5, 1.6);
    assert_eq!(got.iter().filter(|x| x.0 == "animationstart").count(), 2, "{got:?}");
    let ends = run(&mut ui, 1.65, 2.8);
    assert_eq!(ends.iter().filter(|x| x.0 == "animationend").count(), 2, "{ends:?}");
}

#[test]
fn a_removed_node_sends_nothing() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationcancel="a" on-animationend="a" on-transitioncancel="a">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: fadeIn 1s linear }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    at(&mut ui, 0.2);
    let a = ui.find("a").unwrap();
    ui.remove(a).unwrap();
    assert!(run(&mut ui, 0.25, 2.0).is_empty());
    assert_eq!(ui.frame.animator.watched(), 0);
}

#[test]
fn a_handler_in_braces_reads_the_event() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationend={{last = event.type + " " + event.animationName + " " + event.elapsedTime + " [" + event.pseudoElement + "]"}}>
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: fadeIn 0.25s linear }}</style>
          <box id="a" class="a" on-transitionend={{prop = event.propertyName}} style="transition: height 0.1s"/>
        </box>"#
    ));
    run(&mut ui, 0.0, 0.5);
    assert_eq!(ui.data("last").and_then(|v| v.as_str()), Some("animationend fadeIn 0.25 []"));
    assert!(ui.take_actions().is_empty(), "a handler in braces sends no action");
    let a = ui.find("a").unwrap();
    ui.set(a, "height", 80.0).unwrap();
    run(&mut ui, 0.5, 0.8);
    assert_eq!(ui.data("prop").and_then(|v| v.as_str()), Some("height"));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn the_nearest_handler_gets_the_event() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationend="outer">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: fadeIn 0.2s linear }}</style>
          <box id="inner" on-animationend="inner"><box id="a" class="a"/></box>
          <box id="b" class="a"/>
        </box>"#
    ));
    let mut got: Vec<(String, crate::NodeId)> = Vec::new();
    for t in [0.1, 0.3] {
        got.extend(at(&mut ui, t).into_iter().map(|a| (a.name.to_string(), a.target)));
    }
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    assert_eq!(got, vec![("inner".to_string(), a), ("outer".to_string(), b)], "in the order of the nodes, each to its nearest handler");
}

#[test]
fn a_before_node_says_its_pseudo_element() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300" on-animationend={{p = event.pseudoElement}}>
          <style>{KEYFRAMES} .a {{ width: 50; height: 50 }} .a::before {{ content: "x"; animation: fadeIn 0.2s linear }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    run(&mut ui, 0.0, 0.4);
    assert_eq!(ui.data("p").and_then(|v| v.as_str()), Some("::before"));
}

#[test]
fn a_node_that_sleeps_still_ends_on_time() {
    // (out of the window, an opacity animation sleeps: it is not styled)
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300; overflow: hidden" on-animationend="ended">
          <style>{KEYFRAMES} .a {{ position: absolute; left: 2000; width: 50; height: 50; animation: fadeIn 0.5s linear }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    at(&mut ui, 0.1);
    let a = ui.find("a").unwrap();
    assert!(ui.frame.is_asleep(a));
    let wait = ui.next_frame_in().expect("a wake up for the end");
    assert!((wait - 0.4).abs() < 1e-6, "{wait}");
    let got = at(&mut ui, 0.5);
    assert_eq!(got.iter().map(|a| a.event).collect::<Vec<_>>(), vec!["animationend"]);
}

#[test]
fn a_turn_that_sleeps_below_the_fold_sends_its_iterations_and_end_on_time() {
    // (a turn moves the box only around its center: below the fold of the
    // scroll box it cannot be seen, so it sleeps; sleep_tests.rs)
    let mut ui = ui_with(
        r#"<box style="width: 400; height: 300; flex-direction: column">
          <style>@keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
            .list { height: 300; overflow: scroll; flex-direction: column; flex-shrink: 0 }
            .a { width: 50; height: 50; flex-shrink: 0; animation: turn 0.2s linear 3 }</style>
          <box class="list">
            <box style="height: 2000; flex-shrink: 0"/>
            <box id="a" class="a" on-animationstart="a" on-animationiteration="a" on-animationend="a"/>
          </box>
        </box>"#,
    );
    let a = ui.find("a").unwrap();
    let mut got = run(&mut ui, 0.0, 0.1);
    assert!(ui.frame.is_asleep(a), "out of view, it sleeps");
    assert_eq!(ui.frame.stats.styled, 0, "and is not styled");
    got.extend(run(&mut ui, 0.15, 1.0));
    assert_eq!(got, vec![ev("animationstart", "turn", 0.0), ev("animationiteration", "turn", 0.2), ev("animationiteration", "turn", 0.4), ev("animationend", "turn", 0.6)]);
}

#[test]
fn with_no_handler_nothing_is_watched() {
    let mut ui = ui_with(&format!(
        r#"<box style="width: 400; height: 300">
          <style>{KEYFRAMES} .a {{ width: 50; height: 50; animation: pulse 0.2s linear infinite; transition: width 0.2s }}</style>
          <box id="a" class="a"/>
        </box>"#
    ));
    let a = ui.find("a").unwrap();
    ui.set(a, "width", 90.0).unwrap();
    run(&mut ui, 0.0, 1.0);
    assert_eq!((ui.frame.animator.watched(), ui.frame.animator.events_made()), (0, 0));
    // a handler of transitions only: the animations are not watched
    let root = ui.ctx.root().unwrap();
    ui.set(root, "on-transitionend", "t").unwrap();
    ui.set(a, "width", 10.0).unwrap();
    let got = run(&mut ui, 1.0, 1.5);
    assert_eq!(got, vec![ev("transitionend", "width", 0.2)]);
    assert_eq!(ui.frame.animator.events_made(), 1, "no event of a kind without a handler is made");
}
