//! What hover frames cost in the showcase on Vulkan: the pointer goes
//! down the demo list, and over a 3D demo and out again.
//! `cargo test --release -p showcase --test hover_costs -- --ignored --nocapture`

use renderfi::{Action, Input, Ui};
use rf_testkit::{Driver, TestApp, css};
use rf_widgets::skin::Scheme;
use showcase::Showcase;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

/// Where the pointer is in frame `i` of a run (`None`: it stays).
type PointerPath = Box<dyn Fn(usize) -> Option<(f32, f32)>>;

#[test]
#[ignore]
fn hover_costs() {
    use renderfi::time::Instant;
    let Ok(mut gpu) = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) else {
        eprintln!("SKIPPED: no Vulkan device");
        return;
    };
    let (w, h) = (1280.0, 820.0);
    let mut ui = showcase::new_ui(None);
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), (w, h));
    t.set_step(1.0 / 120.0);
    let us = |t0: Instant| t0.elapsed().as_secs_f64() * 1e6;
    // one frame: [update, list, build, record, gpu wait, all]
    let frame = |t: &mut TestApp<App>, gpu: &mut rf_vulkan::VulkanRenderer| -> [f64; 6] {
        let t0 = Instant::now();
        t.tick();
        let update = us(t0);
        let t1 = Instant::now();
        let (list, fonts) = t.ui.prepare_frame(w, h);
        let list_us = us(t1);
        gpu.draw_offscreen(list, fonts, w as u32, h as u32, 1.0, 0xFF00_0000, false).expect("Vulkan draws");
        let s = gpu.stats();
        let parts = [update, list_us, s.build.micros as f64, s.record_micros as f64, s.gpu_micros as f64, 0.0];
        let mut p = parts;
        p[5] = us(t0);
        p
    };
    let list = t.rect(&css("#list"));
    for demo in ["", "effects/flip", "effects/cube", "scrolling/parallax"] {
        if !demo.is_empty() {
            let i = showcase::demos::find(demo).unwrap();
            t.app.0.open(&mut t.ui, i);
        }
        for _ in 0..90 {
            frame(&mut t, &mut gpu);
        }
        let mut runs: Vec<(&str, PointerPath)> = vec![
            ("rest", Box::new(|_| None)),
            ("list hover", Box::new(move |i| Some((list.x + list.width / 2.0, list.y + 4.0 + (i as f32 * 3.0) % (list.height - 8.0))))),
        ];
        if demo.starts_with("effects/") {
            let scene = t.rect(&css("#stage .scene"));
            let inside = (scene.x + scene.width / 2.0, scene.y + scene.height / 2.0);
            let outside = (scene.x + scene.width / 2.0, scene.y + scene.height + 60.0);
            // in for 0.5 s, out for 0.5 s; then in and out again mid-flight
            runs.push(("3D hover", Box::new(move |i| Some(if (i / 60) % 2 == 0 { inside } else { outside }))));
            runs.push(("3D mid-flight", Box::new(move |i| Some(if (i / 25) % 2 == 0 { inside } else { outside }))));
        }
        for (name, at) in runs.drain(..) {
            let n = 240;
            let mut all: [Vec<f64>; 6] = Default::default();
            let (mut changed, mut styled, mut relayouts) = (0, 0usize, 0);
            let (mut pixels, mut instances, mut draws, mut layers_drawn, mut layers_reused) = (0u64, 0usize, 0usize, 0usize, 0usize);
            let (mut laid, mut shaped, mut painted, mut matched) = (0usize, 0usize, 0usize, 0usize);
            for i in 0..n {
                if let Some((x, y)) = at(i) {
                    t.ui.input(Input::PointerMove { x, y });
                }
                let before = t.ui.paint_state();
                let p = frame(&mut t, &mut gpu);
                changed += (t.ui.paint_state() != before) as u32;
                let st = t.ui.stats();
                styled = styled.max(st.styled);
                relayouts += st.relayout as u32;
                (laid, shaped, painted, matched) = (laid + st.laid_out, shaped + st.shaped, painted + st.painted, matched + st.matched);
                for k in 0..6 {
                    all[k].push(p[k]);
                }
                let g = gpu.stats();
                (pixels, instances, draws) = (pixels + g.drawn_pixels, instances.max(g.build.instances), draws.max(g.draws_recorded));
                (layers_drawn, layers_reused) = (layers_drawn + g.build.layers_drawn, layers_reused + g.build.layers_reused);
            }
            let stat = |mut v: Vec<f64>| {
                v.sort_by(f64::total_cmp);
                (v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1])
            };
            let [u, l, b, r, g, a] = all.map(stat);
            eprintln!(
                "{:>20} {name:>13}: all {:.0}/{:.0}/{:.0} us | update {:.0}/{:.0}/{:.0} list {:.0}/{:.0}/{:.0} build {:.0}/{:.0}/{:.0} record {:.0}/{:.0}/{:.0} gpu {:.0}/{:.0}/{:.0} | {changed} changed, styled max {styled}, {relayouts} relayouts | {:.2} Mpx/frame, {instances} inst, {draws} draws, layers drawn {:.2} reused {:.2} | per frame: laid out {:.1}, shaped {:.1}, painted {:.1}, matched {:.1}",
                if demo.is_empty() { "(first)" } else { demo },
                a.0, a.1, a.2, u.0, u.1, u.2, l.0, l.1, l.2, b.0, b.1, b.2, r.0, r.1, r.2, g.0, g.1, g.2,
                pixels as f64 / n as f64 / 1e6,
                layers_drawn as f64 / n as f64,
                layers_reused as f64 / n as f64,
                laid as f64 / n as f64,
                shaped as f64 / n as f64,
                painted as f64 / n as f64,
                matched as f64 / n as f64
            );
        }
    }
}

/// The card flip turns back from where it is when the pointer leaves
/// mid-flight (CSS transitions reverse; they do not start again).
#[test]
fn the_flip_turns_back_from_where_it_is() {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    let i = showcase::demos::find("effects/flip").unwrap();
    t.app.0.open(&mut t.ui, i);
    t.settle();
    t.set_step(1.0 / 60.0);
    let card = t.ui.select("#stage .card").unwrap()[0];
    let scene = t.rect(&css("#stage .scene"));
    let inside = (scene.x + scene.width / 2.0, scene.y + scene.height / 2.0);
    let outside = (scene.x + scene.width / 2.0, scene.y + scene.height + 80.0);
    // the card's width on the screen follows its turn (220 flat, less turned)
    let mut widths = Vec::new();
    t.ui.input(Input::PointerMove { x: inside.0, y: inside.1 });
    for _ in 0..15 {
        t.tick();
        widths.push(t.ui.screen_rect(card).unwrap().width);
    }
    let turned = *widths.last().unwrap();
    assert!(turned < 200.0, "the card turns on hover: {widths:?}");
    // out at a quarter of the way: it turns back from there
    t.ui.input(Input::PointerMove { x: outside.0, y: outside.1 });
    let mut back = 0;
    for _ in 0..45 {
        t.tick();
        widths.push(t.ui.screen_rect(card).unwrap().width);
        if (widths.last().unwrap() - 220.0).abs() > 0.01 {
            back += 1;
        }
    }
    let jump = widths.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(jump < 25.0, "no jump in the turn: {jump} px in one frame ({widths:?})");
    // the way back takes about as long as the way in (CSS shortens a
    // reversed transition), not the whole 700 ms again
    assert!(back <= 22, "the way back takes {back} frames ({widths:?})");
}

/// What a pointer move costs (the hit test and the hover) over a 3D scene
/// (the cube: preserve-3d, translateZ; the card flip mid-turn) and over
/// the flat demo list, without the frame.
/// `cargo test --release -p showcase --test hover_costs hit_test_costs -- --ignored --nocapture`
#[test]
#[ignore]
fn hit_test_costs() {
    use renderfi::time::Instant;
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    let list = t.rect(&css("#list"));
    for (demo, over) in [("effects/cube", "#stage .scene"), ("effects/flip", "#stage .scene"), ("effects/flip", "#list")] {
        let i = showcase::demos::find(demo).unwrap();
        t.app.0.open(&mut t.ui, i);
        // (the cube turns for ever: frames, no settle)
        for _ in 0..30 {
            t.tick();
        }
        let r = if over == "#list" { list } else { t.rect(&css(over)) };
        if demo == "effects/flip" && over != "#list" {
            // mid-turn: the card stands at an angle
            t.ui.input(Input::PointerMove { x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 });
            for _ in 0..20 {
                t.tick();
            }
        }
        let n = 4000;
        let mut times = Vec::with_capacity(n);
        for k in 0..n {
            let (x, y) = (r.x + 2.0 + (k % 97) as f32 / 97.0 * (r.width - 4.0), r.y + 2.0 + (k % 89) as f32 / 89.0 * (r.height - 4.0));
            let t0 = Instant::now();
            t.ui.input(Input::PointerMove { x, y });
            times.push(t0.elapsed().as_secs_f64() * 1e6);
        }
        times.sort_by(f64::total_cmp);
        eprintln!("{demo:>14} over {over:<14}: a pointer move {:.2} us (median), {:.2} us (99%), {:.1} us (worst)", times[n / 2], times[n * 99 / 100], times[n - 1]);
    }
}
