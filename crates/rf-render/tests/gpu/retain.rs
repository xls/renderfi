//! Frames that use what the renderer keeps from the frame before (the
//! instances of unchanged parts, the bytes in its buffers, the picture in
//! its image) show the same pixels as frames that are built, written and
//! drawn in full.
//!
//! A UI gets random changes of the kinds an app makes: a hover, a class,
//! a text, a scroll offset, an animation, a transition, nodes that come
//! and go, an effect that comes and goes. After each change two renderers
//! draw the frame: one keeps everything (the default), the other keeps
//! nothing. The two pictures must be equal, pixel for pixel.
//!
//! `RF_SEED` and `RF_CASES` set the seed and the number of cases. Skipped
//! (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends: each backend's `tests/retain.rs` includes
//! this file. `crate::backend` names the renderer under test.

mod common;

use common::renderer;
use renderfi::{Input, Ui};
use rf_util::Rng;

const W: f32 = 640.0;
const H: f32 = 420.0;

const STYLE: &str = r#"
.app { flex-direction: column; width: 100%; height: 100%; background: #16181d; color: #d8dbe2; font-size: 13 }
.bar { flex-direction: row; height: 36; padding: 6; gap: 8; background: #1e2128; align-items: center }
.btn { padding: 3 10; border-radius: 4; background: #2b303b; transition: background-color 0.3s, opacity 0.3s }
.btn:hover { background: #4a5368 }
.btn.on { background: #3d6fd9 }
.btn.dim { opacity: 0.4 }
.spin { width: 18; height: 18; border-radius: 4; background: #e0a030 }
.spin.on { animation: turn 1s linear infinite }
@keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
.main { flex-direction: row; flex-grow: 1; min-height: 0 }
.side { width: 200; flex-shrink: 0; overflow: scroll; flex-direction: column; background: #1a1c22 }
.row { flex-direction: row; height: 22; padding: 0 8; align-items: center; gap: 6; flex-shrink: 0 }
.row:hover { background: #2a2f3a }
.row.sel { background: #35507a; color: #ffffff }
.dot { width: 9; height: 9; border-radius: 5; background: #4a90d9 }
.cells { flex-grow: 1; flex-basis: 0; min-width: 0; flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 4; padding: 8; overflow: hidden }
.cell { width: 44; height: 28; border-radius: 5; background: linear-gradient(#3a4050, #262a34); box-shadow: 0 1 3 #000000a0; align-items: center; justify-content: center; font-size: 10 }
.cell.hot { background: #a5704a; border: 1 solid #ffd080 }
.cell.soft { filter: blur(1.5px) }
.cell.up { transform: translate(3px, -2px) }
.cell.glass { opacity: 0.5 }
.note { position: absolute; left: 260; top: 120; width: 160; padding: 8; border-radius: 6; background: #404a60e0; z-index: 5 }
"#;

fn markup() -> String {
    let mut s = String::from("<box class=\"app\"><box class=\"bar\"><box id=\"go\" class=\"btn\"><text>Go</text></box><box id=\"stop\" class=\"btn\"><text id=\"label\">Stop</text></box><box id=\"spin\" class=\"spin\"/><text id=\"title\">retain</text></box><box class=\"main\"><box id=\"side\" class=\"side\">");
    for i in 0..60 {
        s.push_str(&format!("<box id=\"row{i}\" class=\"row\"><box class=\"dot\"/><text>Row number {i}</text></box>"));
    }
    s.push_str("</box><box id=\"cells\" class=\"cells\">");
    for i in 0..70 {
        s.push_str(&format!("<box id=\"cell{i}\" class=\"cell\"><text>{i}</text></box>"));
    }
    s.push_str("</box></box></box>");
    s
}

/// One random change, as an app or a user makes it.
fn change(ui: &mut Ui, r: &mut Rng, time: &mut f64, note: &mut Option<renderfi::NodeId>) {
    let node = |ui: &Ui, name: String| ui.find(&name).expect("the node is in the markup");
    match r.below(16) {
        // the pointer moves: hover
        0..=3 => {
            ui.input(Input::PointerMove { x: r.below(W as usize) as f32, y: r.below(H as usize) as f32 });
        }
        4 => {
            ui.input(Input::PointerLeave);
        }
        // the list scrolls
        5 | 6 => {
            ui.input(Input::PointerMove { x: 100.0, y: 200.0 });
            ui.input(Input::Wheel { dx: 0.0, dy: (r.below(120) as f32) - 50.0 });
        }
        // classes: a color, a border, a transition, an animation, an effect layer, a transform
        7 => {
            let row = node(ui, format!("row{}", r.below(60)));
            ui.set_class(row, "sel", r.one_in(2)).unwrap();
        }
        8 | 9 => {
            let cell = node(ui, format!("cell{}", r.below(70)));
            let class = *r.pick(&["hot", "hot", "up", "glass", "soft"]);
            ui.set_class(cell, class, r.one_in(2)).unwrap();
        }
        10 => {
            let button = node(ui, (*r.pick(&["go", "stop"])).to_string());
            ui.set_class(button, r.pick(&["on", "dim"]), r.one_in(2)).unwrap();
        }
        11 => {
            let spin = node(ui, "spin".to_string());
            ui.set_class(spin, "on", r.one_in(2)).unwrap();
        }
        // a text changes
        12 => {
            let label = node(ui, (*r.pick(&["label", "title"])).to_string());
            ui.set(label, "text", *r.pick(&["Stop", "Go on", "retain", "x", "a longer title here"])).unwrap();
        }
        // a node over the others comes and goes
        13 => match note.take() {
            Some(n) => ui.destroy(n).unwrap(),
            None => {
                let root = ui.context().root().expect("a root");
                let n = ui.add(Some(root), "box", "").unwrap();
                ui.set(n, "class", "note").unwrap();
                let t = ui.add(Some(n), "text", "").unwrap();
                ui.set(t, "text", "A note over the cells").unwrap();
                *note = Some(n);
            }
        },
        // only time goes on (animations and transitions move)
        _ => {}
    }
    *time += *r.pick(&[0.0, 0.004, 0.016, 0.1, 0.5]);
    ui.set_time(*time);
}

fn env_number(name: &str, default: u64) -> u64 {
    rf_util::env::number(name).unwrap_or(default)
}

#[test]
fn kept_frames_show_the_same_pixels_as_full_frames() {
    let (Some(mut kept), Some(mut full)) = (renderer(), renderer()) else { return };
    kept.set_keep(true);
    full.set_keep(false);
    let seed = env_number("RF_SEED", 0x7E7A_1A5E_ED00_0001);
    let mut r = Rng::new(seed);
    let (mut partial, mut frames, mut kept_instances) = (0, 0, 0);
    for case in 0..env_number("RF_CASES", 6) {
        let mut ui = Ui::with_threads(0);
        ui.set_time(0.0);
        ui.set_stylesheet("app", STYLE).unwrap();
        let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("markup: {e:#?}"));
        ui.set_root(root).unwrap();
        let scale = *r.pick(&[1.0, 1.0, 1.5]);
        let (width, height) = ((W * scale) as u32, (H * scale) as u32);
        let (mut time, mut note) = (0.0, None);
        for step in 0..60 {
            for _ in 0..r.below(3) {
                change(&mut ui, &mut r, &mut time, &mut note);
            }
            let (list, fonts) = ui.prepare_frame(W, H);
            let a = kept.render_to_surface(list, fonts, width, height, scale, 0xFF16_181D).unwrap();
            let stats = kept.stats();
            let b = full.render_to_surface(list, fonts, width, height, scale, 0xFF16_181D).unwrap();
            frames += 1;
            partial += (stats.drawn_pixels < width as u64 * height as u64) as usize;
            kept_instances += stats.build.kept_instances;
            let (pa, pb): (Vec<u32>, Vec<u32>) = (a.rows().flatten().copied().collect(), b.rows().flatten().copied().collect());
            if pa != pb {
                let differ = pa.iter().zip(&pb).filter(|(x, y)| x != y).count();
                let first = pa.iter().zip(&pb).position(|(x, y)| x != y).unwrap();
                let dir = common::out_dir();
                std::fs::create_dir_all(&dir).unwrap();
                let name = |kind: &str| dir.join(format!("retain-{}-{kind}.png", crate::backend::FILE));
                a.save(&name("kept")).unwrap();
                b.save(&name("full")).unwrap();
                panic!(
                    "RF_SEED={seed} case {case} step {step}: {differ} pixels differ between the kept frame and the full frame, the first at {},{} ({:08x} against {:08x}); {} of {} pixels were drawn again; pictures in {}",
                    first % width as usize,
                    first / width as usize,
                    pa[first],
                    pb[first],
                    stats.drawn_pixels,
                    width as u64 * height as u64,
                    dir.display()
                );
            }
        }
    }
    println!("{}: {frames} frames, {partial} drew only a part, {kept_instances} instances were kept", crate::backend::NAME);
    // the test must test something: most frames change little
    assert!(partial * 3 > frames, "only {partial} of {frames} frames drew a part of the picture");
    assert!(kept_instances > 0, "no instance was kept");
}
