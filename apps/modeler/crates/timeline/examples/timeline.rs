//! The timeline without a window: pictures of both modes, and timings.
//! Everything is headless: the input events go only to the `Ui`.
//!
//!   cargo run --release -p modeler-timeline --example timeline   # -> out/timeline-*.png

#[path = "../tests/common/mod.rs"]
mod common;

use common::{DARK, Harness, LIGHT};
use renderfi::{Input, Modifiers, PointerButton};
use timeline::{GraphKind, Mode, demo};
use std::time::Instant;

const W: f32 = 1600.0;
const H: f32 = 560.0;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for (theme, css) in [("dark", DARK), ("light", LIGHT)] {
        shots(theme, css);
    }
    timings();
}

fn shots(theme: &str, css: &str) {
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let shift = Modifiers { shift: true, ..Default::default() };

    // layers: a few keys selected, the pointer over a key
    let mut h = Harness::new(demo::timeline(), css, W, H);
    let keys = h.nodes_of_type("tl-key");
    h.click(h.center(keys[1]));
    h.click_with(h.center(keys[2]), shift);
    h.click_with(h.center(keys[6]), shift);
    h.move_to(h.center(keys[10]));
    h.png(&format!("out/timeline-layers-{theme}.png"));

    // the key menu
    let at = h.center(keys[2]);
    h.press(at, PointerButton::Secondary, Modifiers::default());
    h.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Secondary });
    h.settle();
    h.ui.set_time(1.0);
    h.png(&format!("out/timeline-menu-{theme}.png"));

    // zoomed in on the clips: waveforms and the film strip
    let mut h = Harness::new(demo::timeline(), css, W, H);
    let view = h.rect(h.node("tl-view"));
    h.wheel((view.x + view.width * 0.45, view.y + 200.0), -260.0, ctrl);
    h.png(&format!("out/timeline-zoom-{theme}.png"));

    // the graph editor: Position and Rotation, a key with its handles
    let mut h = Harness::new(demo::timeline(), css, W, H);
    h.view.set_mode(&mut h.ui, &h.model, Mode::Graph).unwrap();
    h.settle();
    let keys = h.nodes_of_type("tl-graph-key");
    h.click(h.center(keys[1]));
    h.click_with(h.center(keys[2]), shift);
    h.png(&format!("out/timeline-graph-{theme}.png"));

    // only the Rotation of the second layer: its bezier key
    let rotation = h.nodes_of_type("text").into_iter().find(|&n| h.ui.get(n, "text").unwrap().as_str() == Some("Rotation")).unwrap();
    h.click(h.center(rotation));
    let keys = h.nodes_of_type("tl-graph-key");
    h.click(h.center(keys[2]));
    h.click_with(h.center(keys[1]), shift);
    h.move_to(h.center(keys[3]));
    h.png(&format!("out/timeline-curve-{theme}.png"));

    // the same as a speed graph, with the influence handles of a key
    h.view.set_graph_kind(&mut h.ui, &h.model, GraphKind::Speed).unwrap();
    let keys = h.nodes_of_type("tl-graph-key");
    h.click(h.center(keys[1]));
    h.png(&format!("out/timeline-speed-{theme}.png"));
}

/// Layout times of the common steps, on a timeline with 400 keys.
fn timings() {
    let mut h = Harness::new(demo::stress(10, 20), DARK, W, 900.0);
    let keys = h.nodes_of_type("tl-key");
    let view = h.rect(h.node("tl-view"));
    println!("\n{} nodes, {} keys", h.frame().0.nodes, keys.len());
    let n = 200;
    let run = |name: &str, h: &mut Harness, step: &mut dyn FnMut(&mut Harness, usize)| {
        let (mut layout, mut list) = (0, 0);
        let (mut st, mut fl, mut tx, mut re) = (0, 0, 0, 0);
        let t = Instant::now();
        for i in 0..n {
            step(h, i);
            let (stats, _) = h.frame();
            layout += stats.layout_micros;
            st += stats.style_micros; fl += stats.flex_micros; tx += stats.text_micros; re += stats.relayout as u32;
            let t = Instant::now();
            h.ui.display_list();
            list += t.elapsed().as_micros();
        }
        let total = t.elapsed().as_micros() as f64 / n as f64;
        println!("   style {} flex {} text {} relayouts {}", st / n as u128, fl / n as u128, tx / n as u128, re);
        println!("{name:<28} layout {:>4} us   display list {:>4} us   whole step {:>5.0} us", layout / n as u128, list / n as u128, total);
    };
    run("hover over keys", &mut h, &mut |h, i| h.move_to((view.x + 20.0 + (i % 100) as f32 * 9.0, view.y + 36.0 + (i % 7) as f32 * 23.0)));
    let ruler = h.rect(h.node("tl-ruler"));
    h.press((ruler.x + 100.0, ruler.y + 8.0), PointerButton::Primary, Modifiers::default());
    run("scrub the playhead", &mut h, &mut |h, i| h.move_to((ruler.x + 100.0 + (i % 150) as f32 * 5.0, ruler.y + 8.0)));
    h.release((ruler.x + 100.0, ruler.y + 8.0));
    h.wheel((view.x + 300.0, view.y + 100.0), -150.0, Modifiers { ctrl: true, ..Default::default() });
    run("pan (wheel)", &mut h, &mut |h, i| {
        h.input(Input::Wheel { dx: 0.0, dy: if i % 40 < 20 { 12.0 } else { -12.0 } });
    });
    h.ui.set_modifiers(Modifiers { ctrl: true, ..Default::default() });
    run("zoom (Ctrl+wheel)", &mut h, &mut |h, i| {
        h.input(Input::Wheel { dx: 0.0, dy: if i % 40 < 20 { -12.0 } else { 12.0 } });
    });
    h.ui.set_modifiers(Modifiers::default());
    h.settle();
    let keys = h.nodes_of_type("tl-key");
    let from = h.center(keys[45]);
    h.press(from, PointerButton::Primary, Modifiers::default());
    run("drag a key", &mut h, &mut |h, i| h.move_to((from.0 + 6.0 + (i % 60) as f32 * 2.0, from.1)));
    h.release(from);

    // the clips: a new waveform drawing at every zoom step
    let mut h = Harness::new(demo::timeline(), DARK, W, H);
    let view = h.rect(h.node("tl-view"));
    h.move_to((view.x + view.width * 0.5, view.y + 200.0));
    h.ui.set_modifiers(Modifiers { ctrl: true, ..Default::default() });
    run("zoom with 3 waveforms", &mut h, &mut |h, i| {
        h.input(Input::Wheel { dx: 0.0, dy: if i % 60 < 30 { -10.0 } else { 10.0 } });
    });
}
