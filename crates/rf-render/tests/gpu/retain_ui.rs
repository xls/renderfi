//! The UI of the `retain` test and the random changes it gets: shared by
//! the test (`retain.rs`) and by the window check of a backend (the
//! rf-vulkan example `retain_window`).

use renderfi::{Input, Ui};
use rf_util::Rng;

pub const W: f32 = 640.0;
pub const H: f32 = 420.0;

pub const STYLE: &str = r#"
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

pub fn markup() -> String {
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
pub fn change(ui: &mut Ui, r: &mut Rng, time: &mut f64, note: &mut Option<renderfi::NodeId>) {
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

/// The UI, loaded.
pub fn new_ui() -> Ui {
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    ui.set_stylesheet("app", STYLE).unwrap();
    let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("markup: {e:#?}"));
    ui.set_root(root).unwrap();
    ui
}
