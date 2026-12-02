//! What cannot be seen costs nothing per frame: a large subtree that is
//! `display: none`, `visibility: hidden`, scrolled out of its container or
//! clipped away does not make a frame of the rest of the UI slower.
//!
//! The tests count the nodes a frame styles. The ignored bench
//! (`frame_costs`) measures the time:
//! `cargo test --release -p renderfi --test unseen -- --ignored --nocapture`

use renderfi::{Input, NodeId, Ui};

const W: f32 = 800.0;
const H: f32 = 600.0;

const CSS: &str = r#"
@keyframes pulse { from { background-color: #204060 } to { background-color: #60a0e0 } }
@keyframes fade { from { opacity: 0.2 } to { opacity: 1 } }
@keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
.bar { flex-direction: row; height: 40; flex-shrink: 0 }
.button { width: 60; height: 30; background-color: #303030 }
.button:hover { background-color: #505050 }
.spinner { width: 24; height: 24; background-color: #c0c0c0; animation: turn 1s linear infinite }
.row { flex-direction: row; height: 20; flex-shrink: 0 }
.cell { width: 50; height: 18; background-color: #282828 }
.pulse { animation: pulse 2s linear infinite alternate }
.fade { animation: fade 3s linear infinite alternate }
"#;

/// How the large subtree is kept out of sight.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Big {
    /// There is no large subtree.
    Absent,
    DisplayNone,
    VisibilityHidden,
    /// Below the visible part of a scroll container.
    ScrolledOut,
    /// Far to the left inside a box that clips.
    Clipped,
    /// In view (the cost that the other ways must not have).
    Shown,
}

struct App {
    ui: Ui,
    time: f64,
    /// A node of the large subtree with a running animation.
    probe: Option<NodeId>,
    list: Option<NodeId>,
    /// The box the rows are in.
    inside: Option<NodeId>,
}

/// The app: a bar of buttons, a spinner, and `rows` rows of the large
/// subtree (8 cells each; every fifth row has two animated cells).
fn app(big: Big, rows: usize) -> App {
    app_with(big, rows, true)
}

/// `moving`: the large subtree has animated cells.
fn app_with(big: Big, rows: usize, moving: bool) -> App {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 800; height: 600").unwrap();
    ui.set_root(root).unwrap();
    let bar = ui.add(Some(root), "box", "").unwrap();
    ui.add_class(bar, "bar").unwrap();
    for _ in 0..10 {
        let b = ui.add(Some(bar), "box", "").unwrap();
        ui.add_class(b, "button").unwrap();
    }
    let spinner = ui.add(Some(bar), "box", "").unwrap();
    ui.add_class(spinner, "spinner").unwrap();
    // a list that is always in view
    let near = ui.add(Some(root), "box", "flex-direction: column; height: 200; flex-shrink: 0; overflow: hidden").unwrap();
    fill(&mut ui, near, 10, true);
    let mut probe = None;
    let mut list = None;
    let mut rows_in = None;
    if big != Big::Absent {
        let holder_css = match big {
            Big::DisplayNone => "display: none; flex-direction: column",
            Big::VisibilityHidden => "visibility: hidden; flex-direction: column; height: 100; flex-shrink: 0; overflow: hidden",
            Big::ScrolledOut | Big::Shown => "flex-direction: column; height: 300; flex-shrink: 0; overflow: scroll",
            Big::Clipped => "flex-direction: column; height: 100; flex-shrink: 0; overflow: hidden",
            Big::Absent => unreachable!(),
        };
        let holder = ui.add(Some(root), "box", holder_css).unwrap();
        let mut inside = holder;
        if big == Big::ScrolledOut {
            // the first screens of the container are empty: the rows start far below
            ui.add(Some(holder), "box", "height: 2000; flex-shrink: 0").unwrap();
        }
        if big == Big::Clipped {
            inside = ui.add(Some(holder), "box", "flex-direction: column; position: relative; margin-left: -5000; width: 400; flex-shrink: 0").unwrap();
        }
        probe = fill(&mut ui, inside, rows, moving);
        list = Some(holder);
        rows_in = Some(inside);
    }
    let mut app = App { ui, time: 0.0, probe, list, inside: rows_in };
    for _ in 0..3 {
        app.frame();
    }
    app
}

/// `rows` rows of 8 cells under `parent`. Gives an animated cell.
fn fill(ui: &mut Ui, parent: NodeId, rows: usize, moving: bool) -> Option<NodeId> {
    let mut probe = None;
    for r in 0..rows {
        let row = ui.add(Some(parent), "box", "").unwrap();
        ui.add_class(row, "row").unwrap();
        for c in 0..8 {
            let cell = ui.add(Some(row), "box", "").unwrap();
            ui.add_class(cell, "cell").unwrap();
            if moving && r % 5 == 0 && c < 2 {
                ui.add_class(cell, if c == 0 { "pulse" } else { "fade" }).unwrap();
                probe = probe.or(Some(cell));
            }
        }
    }
    probe
}

impl App {
    /// One frame, 1/60 s later: the update and the display list. Gives
    /// the number of nodes the update styled.
    fn frame(&mut self) -> usize {
        self.time += 1.0 / 60.0;
        self.ui.set_time(self.time);
        let stats = self.ui.update(W, H);
        self.ui.display_list();
        stats.styled
    }

    fn pointer(&mut self, i: usize) -> usize {
        self.ui.input(Input::PointerMove { x: (i % 10) as f32 * 60.0 + 30.0, y: 15.0 });
        self.frame()
    }
}

const HIDDEN: [Big; 4] = [Big::DisplayNone, Big::VisibilityHidden, Big::ScrolledOut, Big::Clipped];

#[test]
fn a_frame_styles_no_node_that_cannot_be_seen() {
    let mut base = app(Big::Absent, 0);
    let want: Vec<usize> = (0..20).map(|i| base.pointer(i)).collect();
    assert!(want.iter().all(|&n| n > 0), "the spinner and the buttons are styled: {want:?}");
    for big in HIDDEN {
        let mut a = app(big, 400);
        let got: Vec<usize> = (0..20).map(|i| a.pointer(i)).collect();
        assert_eq!(got, want, "{big:?}: nodes styled per frame");
    }
    // (in view, the animated cells are styled in every frame)
    let mut shown = app(Big::Shown, 400);
    assert!(shown.pointer(0) > want[0], "cells in view move");
}

#[test]
fn can_be_seen_says_what_shows() {
    for big in HIDDEN {
        let mut a = app(big, 40);
        let (probe, list) = (a.probe.unwrap(), a.list.unwrap());
        assert!(!a.ui.can_be_seen(probe), "{big:?}: the cell");
        // (the scroll container itself is in view; its rows are not)
        assert_eq!(a.ui.can_be_seen(list), matches!(big, Big::ScrolledOut | Big::Clipped | Big::VisibilityHidden), "{big:?}: the box around the rows");
    }
    let mut a = app(Big::Shown, 40);
    let probe = a.probe.unwrap();
    assert!(a.ui.can_be_seen(probe));
    // the last row is below the visible part of the list
    let last = *a.ui.select(".row").unwrap().last().unwrap();
    assert!(!a.ui.can_be_seen(last));
    a.ui.set_scroll_offset(a.list.unwrap(), 0.0, 1.0e6);
    a.frame();
    assert!(a.ui.can_be_seen(last));
    assert!(!a.ui.can_be_seen(probe));
}

/// Moving nodes out of sight do not keep the app awake.
#[test]
fn only_what_shows_keeps_the_ui_animating() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 800; height: 600").unwrap();
    ui.set_root(root).unwrap();
    let holder = ui.add(Some(root), "box", "display: none; flex-direction: column").unwrap();
    let cell = ui.add(Some(holder), "box", "").unwrap();
    ui.add_class(cell, "cell").unwrap();
    ui.add_class(cell, "pulse").unwrap();
    for f in 1..5 {
        ui.set_time(f as f64 / 60.0);
        ui.update(W, H);
    }
    assert!(!ui.is_animating(), "nothing that moves can be seen");
    ui.set_style(holder, "display: flex").unwrap();
    ui.update(W, H);
    assert!(ui.is_animating(), "the cell shows and moves");
}

/// The background color of a `pulse` cell at `time`.
fn pulse_at(time: f64) -> u32 {
    let mut p = (time % 4.0) / 2.0;
    if p > 1.0 {
        p = 2.0 - p;
    }
    let mix = |a: u32, b: u32| (a as f64 + (b as f64 - a as f64) * p).round() as u32;
    0xFF00_0000 | mix(0x20, 0x60) << 16 | mix(0x40, 0xa0) << 8 | mix(0x60, 0xe0)
}

fn close(a: u32, b: u32) -> bool {
    (0..4).all(|i| ((a >> (i * 8)) & 0xFF).abs_diff((b >> (i * 8)) & 0xFF) <= 2)
}

#[test]
fn an_animation_that_comes_into_view_shows_the_value_of_now() {
    // scrolled into view: the first frame that shows the cell has the color of that time
    let mut a = app(Big::ScrolledOut, 400);
    for _ in 0..100 {
        a.frame();
    }
    let (list, probe) = (a.list.unwrap(), a.probe.unwrap());
    a.ui.set_scroll_offset(list, 0.0, 2000.0);
    a.frame();
    let got = a.ui.layout(probe).unwrap().style.paint.background;
    assert!(close(got, pulse_at(a.time)), "scrolled in: {got:08x}, not {:08x}", pulse_at(a.time));
    a.frame();
    let got = a.ui.layout(probe).unwrap().style.paint.background;
    assert!(close(got, pulse_at(a.time)), "the frame after: {got:08x}, not {:08x}", pulse_at(a.time));
    // out of view again and back
    a.ui.set_scroll_offset(list, 0.0, 0.0);
    for _ in 0..50 {
        a.frame();
    }
    a.ui.set_scroll_offset(list, 0.0, 2000.0);
    a.frame();
    let got = a.ui.layout(probe).unwrap().style.paint.background;
    assert!(close(got, pulse_at(a.time)), "scrolled in again: {got:08x}, not {:08x}", pulse_at(a.time));

    // display: none taken away
    let mut a = app(Big::DisplayNone, 400);
    for _ in 0..100 {
        a.frame();
    }
    let (list, probe) = (a.list.unwrap(), a.probe.unwrap());
    a.ui.set_style(list, "display: flex; flex-direction: column; height: 300; flex-shrink: 0; overflow: hidden").unwrap();
    a.frame();
    // (an animation starts when its node gets a box, as in CSS: it is somewhere in its first cycle)
    assert!(a.ui.layout(probe).is_some(), "the cell has a box now");
    let first = a.ui.layout(probe).unwrap().style.paint.background;
    for _ in 0..30 {
        a.frame();
    }
    assert_ne!(a.ui.layout(probe).unwrap().style.paint.background, first, "it moves");

    // moved into view by a style change of the box around it
    let mut a = app(Big::Clipped, 400);
    for _ in 0..100 {
        a.frame();
    }
    let probe = a.probe.unwrap();
    let inside = a.inside.unwrap();
    a.ui.set_style(inside, "flex-direction: column; position: relative; margin-left: 0; width: 400; flex-shrink: 0").unwrap();
    a.frame();
    let got = a.ui.layout(probe).unwrap().style.paint.background;
    assert!(close(got, pulse_at(a.time)), "moved in: {got:08x}, not {:08x}", pulse_at(a.time));
}

/// A scroll frame of a page whose app writes nothing styles no node: a
/// pulse out of view sleeps also below a box with a `z-index`, an opacity
/// and a backdrop, and after a `preserve-3d` box was somewhere on the
/// page; keyframes that keep their end (`both`) are not styled again.
/// (The port's News: an "On air" chip's pulse at the top of the feed, and
/// cards that rose in, were styled in every scroll frame.)
#[test]
fn a_scroll_frame_styles_no_resting_or_hidden_animation() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet(
        "main",
        r#"
        @keyframes fade { from { opacity: 0.2 } to { opacity: 1 } }
        @keyframes rise { from { opacity: 0; transform: translateY(20px) } }
        .card { position: relative; z-index: 1; opacity: 0.9; backdrop-filter: blur(4px); height: 60; flex-shrink: 0 }
        .dot { width: 6; height: 6; animation: fade 1s ease-in-out infinite }
        .rise { height: 40; flex-shrink: 0; animation: rise 0.2s both }
        .flip { width: 40; height: 40; transform-style: preserve-3d; transform: rotateY(10deg) }
        "#,
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 800; height: 600").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "flex-direction: column; height: 600; flex-shrink: 0; overflow: scroll").unwrap();
    let flip = ui.add(Some(list), "box", "").unwrap();
    ui.add_class(flip, "flip").unwrap();
    let card = ui.add(Some(list), "box", "").unwrap();
    ui.add_class(card, "card").unwrap();
    let dot = ui.add(Some(card), "box", "").unwrap();
    ui.add_class(dot, "dot").unwrap();
    let mut risen = Vec::new();
    for _ in 0..20 {
        let r = ui.add(Some(list), "box", "").unwrap();
        ui.add_class(r, "rise").unwrap();
        risen.push(r);
    }
    ui.add(Some(list), "box", "height: 4000; flex-shrink: 0").unwrap();
    let mut time = 0.0;
    let mut frame = |ui: &mut Ui| {
        time += 1.0 / 60.0;
        ui.set_time(time);
        let s = ui.update(W, H);
        ui.display_list();
        s.styled
    };
    for _ in 0..30 {
        frame(&mut ui);
    }
    let end = |ui: &Ui| ui.layout(risen[0]).unwrap().style.paint.opacity;
    assert_eq!(end(&ui), 1.0, "risen: at its end");
    // the 3D box goes: the page had one
    ui.destroy(flip).unwrap();
    frame(&mut ui);
    // in view, the pulse moves: one node a frame
    ui.set_scroll_offset(list, 0.0, 10.0);
    assert_eq!(frame(&mut ui), 1, "the pulse in view");
    // out of view: a scroll frame styles nothing
    let mut styled = Vec::new();
    for k in 0..20 {
        ui.set_scroll_offset(list, 0.0, 1000.0 + 30.0 * k as f32);
        styled.push(frame(&mut ui));
    }
    assert!(styled.iter().all(|&n| n == 0), "nodes styled per scroll frame: {styled:?}");
    assert!(!ui.is_animating(), "nothing that moves can be seen");
    // back in view: at their end still
    ui.set_scroll_offset(list, 0.0, 0.0);
    frame(&mut ui);
    assert_eq!(end(&ui), 1.0);
    // a tool moves the clock back: the keyframes that kept their end move again
    ui.seek_animations(0.1);
    frame(&mut ui);
    let mid = end(&ui);
    assert!(mid > 0.0 && mid < 1.0, "seeked: {mid}");
}

/// The time of a frame with and without a large subtree out of sight.
#[test]
#[ignore]
fn frame_costs() {
    use rf_util::time::Instant;
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let rows = 2500; // 22500 nodes, 1000 of them animated
    eprintln!("a frame of the UI, in microseconds (median of 300): an animation elsewhere; a pointer move over the buttons");
    let all = [Big::Absent, Big::DisplayNone, Big::VisibilityHidden, Big::ScrolledOut, Big::Clipped, Big::Shown];
    for (big, moving) in all.into_iter().map(|b| (b, true)).chain(all.into_iter().skip(1).map(|b| (b, false))) {
        let mut a = app_with(big, if big == Big::Absent { 0 } else { rows }, moving);
        for i in 0..20 {
            a.pointer(i);
        }
        let mut styled = 0;
        let idle: Vec<f64> = (0..300)
            .map(|_| {
                let t0 = Instant::now();
                styled = a.frame();
                t0.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        let hover: Vec<f64> = (0..300)
            .map(|i| {
                let t0 = Instant::now();
                a.pointer(i);
                t0.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        eprintln!("unseen {:<26} animation frame {:8.1} us ({styled:4} nodes styled)   pointer move {:8.1} us", format!("{big:?}{}:", if moving { "" } else { " (still)" }), median(idle), median(hover));
    }
}
