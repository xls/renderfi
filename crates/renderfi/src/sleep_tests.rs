//! Animations of nodes that cannot be seen sleep (frame.rs, `sleep_pass`):
//! they are not styled, laid out or painted per frame, their clocks run
//! on, and they show the value of the time they come into view. A moving
//! transform sleeps when all it can reach in any frame is out of view
//! (animate.rs, `Reach`). A layout that moves keeps running: it can push
//! the boxes that are seen.

use crate::{NodeId, Ui};

const W: f32 = 400.0;
const H: f32 = 300.0;

struct App {
    ui: Ui,
    t: f64,
}

impl App {
    fn new(markup: &str) -> App {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        ui.update(W, H);
        ui.display_list();
        App { ui, t: 0.0 }
    }

    /// One frame: (nodes styled, nodes laid out).
    fn frame(&mut self) -> (usize, usize) {
        self.t += 1.0 / 60.0;
        self.ui.set_time(self.t);
        let s = self.ui.update(W, H);
        self.ui.display_list();
        (s.styled, s.laid_out)
    }

    fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node {id}"))
    }

    fn asleep(&self, id: &str) -> bool {
        self.ui.frame.is_asleep(self.node(id))
    }

    fn opacity(&self, id: &str) -> f32 {
        self.ui.layout(self.node(id)).unwrap().style.paint.opacity
    }

    /// The angle of the first function of the node's transform list.
    fn turn(&self, id: &str) -> f32 {
        let t = self.ui.layout(self.node(id)).unwrap().style.paint.transform.as_deref().map(|t| t.list.0[0]);
        match t {
            Some(rf_core::style::TransformFn::Rotate(a)) => a,
            other => panic!("{id}: not turned: {other:?}"),
        }
    }
}

/// `fade 1s linear infinite alternate`, from 1 to 0.4, at `t`.
fn fade_at(t: f64) -> f32 {
    let mut p = t % 2.0;
    if p > 1.0 {
        p = 2.0 - p;
    }
    (1.0 - 0.6 * p) as f32
}

/// `turn 3s linear infinite`, 0 to 360 degrees, at `t`.
fn turn_at(t: f64) -> f32 {
    ((t % 3.0) / 3.0 * 360.0) as f32
}

const PAGE: &str = r#"<box style="width: 400; height: 300; flex-direction: column">
  <style>
    @keyframes fade { from { opacity: 1 } to { opacity: 0.4 } }
    @keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
    @keyframes slide { from { transform: translateY(0px) } to { transform: translateY(-1000px) } }
    .list { height: 300; overflow: scroll; flex-direction: column; flex-shrink: 0 }
    .row { position: relative; height: 40; flex-shrink: 0; flex-direction: row; background-color: #303030 }
    .pulse { animation: fade 1s linear infinite alternate }
    .badge { position: absolute; right: 4; top: 4; width: 10; height: 10; z-index: 1; background-color: #c03030 }
    .pic { width: 30; height: 30; background-color: #8080c0; animation: turn 3s linear infinite }
    .slide { animation: slide 2s linear infinite }
    .far { height: 0; transform: translate(-9000px, 0); flex-direction: column; flex-shrink: 0 }
  </style>
  <box id="list" class="list">
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box id="r" class="row pulse"><box id="p" class="pic"/><box class="badge"/></box>
    <box class="far"><box id="f" class="row pulse"><box id="fp" class="pic"/><box class="badge"/></box></box>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box id="s" class="row slide"/>
  </box>
</box>"#;

/// A pulsing row below the fold (with a lifted badge and a turning
/// picture), and one moved far away by a transform: no style, no layout
/// per frame. Scrolled into view, the first frame shows the values of
/// that time.
#[test]
fn an_off_screen_pulsing_row_costs_no_style_or_layout_per_frame() {
    let mut a = App::new(PAGE);
    for _ in 0..10 {
        a.frame();
    }
    for id in ["r", "p", "f", "fp"] {
        assert!(a.asleep(id), "{id} sleeps");
    }
    // (a slide of 1000 px up can reach the view: it runs)
    assert!(!a.asleep("s"), "the slide runs");
    a.ui.destroy(a.node("s")).unwrap();
    a.frame();
    let work: Vec<(usize, usize)> = (0..30).map(|_| a.frame()).collect();
    assert!(work.iter().all(|&w| w == (0, 0)), "styled and laid out per frame: {work:?}");
    assert!(!a.ui.is_animating(), "nothing that moves can be seen");
    // scrolled into view: the values of now at once
    a.ui.set_scroll_offset(a.node("list"), 0.0, 700.0);
    a.frame();
    assert!(!a.asleep("r") && !a.asleep("p"));
    assert!((a.opacity("r") - fade_at(a.t)).abs() < 0.01, "the pulse: {} at {}, not {}", a.opacity("r"), a.t, fade_at(a.t));
    assert!((a.turn("p") - turn_at(a.t)).abs() < 0.5, "the picture: {} at {}, not {}", a.turn("p"), a.t, turn_at(a.t));
    assert!(a.ui.is_animating());
    // the one far away still sleeps
    assert!(a.asleep("f") && a.asleep("fp"));
    // and they move on
    for _ in 0..20 {
        a.frame();
    }
    assert!((a.opacity("r") - fade_at(a.t)).abs() < 0.01);
    assert!((a.turn("p") - turn_at(a.t)).abs() < 0.5);
    // out of view again: asleep again
    a.ui.set_scroll_offset(a.node("list"), 0.0, 0.0);
    a.frame();
    assert!(a.asleep("r") && a.asleep("p"));
    assert_eq!(a.frame(), (0, 0));
}

/// A height that moves above the view of a scroll box pushes the rows that
/// are seen: it runs. Under `content-visibility: hidden` nothing of it is
/// laid out: it sleeps.
#[test]
fn a_layout_animation_that_pushes_visible_content_still_runs() {
    let mut a = App::new(
        r#"<box style="width: 400; height: 300; flex-direction: column">
          <style>
            @keyframes grow { from { height: 40px } to { height: 200px } }
            .list { height: 300; overflow: scroll; flex-direction: column; flex-shrink: 0 }
            .row { height: 40; flex-shrink: 0; background-color: #303030 }
            .grow { flex-shrink: 0; background-color: #806040; animation: grow 1s linear infinite alternate }
          </style>
          <box id="list" class="list">
            <box id="g" class="grow"/>
            <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
            <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
            <box id="seen" class="row"/>
            <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
            <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
          </box>
          <box style="content-visibility: hidden; height: 10; flex-shrink: 0"><box id="cv" class="grow"/></box>
        </box>"#,
    );
    // the growing box is above the view, the row "seen" in it
    a.ui.set_scroll_offset(a.node("list"), 0.0, 400.0);
    for _ in 0..3 {
        a.frame();
    }
    let g = a.ui.screen_rect(a.node("g")).unwrap();
    assert!(g.y + g.height <= 0.0, "the growing box is out of view: {g:?}");
    assert!(a.ui.can_be_seen(a.node("seen")));
    assert!(!a.asleep("g"), "it pushes what is seen: it runs");
    let y0 = a.ui.screen_rect(a.node("seen")).unwrap().y;
    for _ in 0..10 {
        a.frame();
    }
    let y1 = a.ui.screen_rect(a.node("seen")).unwrap().y;
    assert!(y1 > y0 + 10.0, "the row is pushed down: {y0} -> {y1}");
    // (what is inside a skipped node is not even styled: it never starts)
    assert!(a.asleep("cv") || a.ui.frame.never_styled(a.node("cv")), "under content-visibility: hidden it does not run");
}

/// A pulse in a `visibility: hidden` box whose children are hidden too
/// sleeps; a child that turns `visible` wakes it.
#[test]
fn a_hidden_pulse_sleeps_until_a_child_shows() {
    let mut a = App::new(
        r#"<box style="width: 400; height: 300; flex-direction: column">
          <style>
            @keyframes fade { from { opacity: 1 } to { opacity: 0.4 } }
            .pulse { height: 40; flex-shrink: 0; visibility: hidden; animation: fade 1s linear infinite alternate }
            .kid { width: 20; height: 20; background-color: #c0c0c0 }
          </style>
          <box id="h" class="pulse"><box id="k" class="kid"/></box>
        </box>"#,
    );
    for _ in 0..3 {
        a.frame();
    }
    assert!(a.asleep("h"), "nothing of it shows");
    assert_eq!(a.frame(), (0, 0));
    let k = a.node("k");
    a.ui.set_style(k, "visibility: visible").unwrap();
    a.frame();
    a.frame();
    assert!(!a.asleep("h"), "its child shows");
    assert!((a.opacity("h") - fade_at(a.t)).abs() < 0.01, "{} at {}", a.opacity("h"), a.t);
}

/// A slide still in its delay, below the fold: it does not sleep, so when
/// the delay ends it moves into view at once.
#[test]
fn a_slide_in_its_delay_does_not_sleep() {
    let mut a = App::new(
        r#"<box style="width: 400; height: 300; flex-direction: column">
          <style>
            @keyframes up { from { transform: translateY(0px) } to { transform: translateY(-1000px) } }
            .list { height: 300; overflow: scroll; flex-direction: column; flex-shrink: 0 }
            .s { height: 40; flex-shrink: 0; background-color: #c0c0c0; animation: up 1s linear 0.5s }
          </style>
          <box class="list">
            <box style="height: 1000; flex-shrink: 0"/>
            <box id="s" class="s"/>
          </box>
        </box>"#,
    );
    for _ in 0..10 {
        a.frame();
    }
    assert!(!a.asleep("s"), "in its delay");
    for _ in 0..50 {
        a.frame();
    }
    let moved = a.ui.layout(a.node("s")).unwrap().style.paint.transform.as_deref().map(|t| t.list.0[0]);
    match moved {
        Some(rf_core::style::TransformFn::Translate { y, .. }) => assert!(y < -100.0, "it moves: {y}"),
        other => panic!("not moved: {other:?}"),
    }
}
