//! Timings of the code editor with 10,000 lines of Rust (`--lines N` for
//! another size, `--all` for 10,000, 100,000 and 1,000,000 lines), and a
//! picture of it in out/code_bench.png:
//!   cargo run --release -p rf-widgets --example code_bench [-- --all]
//! Each step is input plus a frame (styles, layout, the editor's paint and
//! the display list), no pixels.

use renderfi::{Input, Key, Modifiers, Ui};
use rf_widgets::code::{self, FindOptions};
use renderfi::time::Instant;

const BLOCK: &str = r#"/// Item {i}: a struct with a few fields.
#[derive(Clone, Debug)]
pub struct Item{i} {
    name: String,
    count: usize,
    weight: f64,
}

impl Item{i} {
    pub fn new(name: &str) -> Self {
        Item{i} { name: name.to_string(), count: {i}, weight: 1.5 }
    }

    /* the total, as "weight times count" */
    pub fn total(&self) -> f64 {
        self.weight * self.count as f64 // never negative
    }
}

"#;

fn source(lines: usize) -> String {
    let mut s = String::new();
    let mut i = 0;
    while s.bytes().filter(|&b| b == b'\n').count() < lines {
        // (counted per block: cheap enough for a benchmark's setup)
        for _ in 0..1000 {
            s.push_str(&BLOCK.replace("{i}", &i.to_string()));
            i += 1;
        }
    }
    let cut = s.match_indices('\n').nth(lines - 1).map_or(s.len(), |(k, _)| k);
    s.truncate(cut);
    s
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lines = args.iter().position(|a| a == "--lines").and_then(|i| args.get(i + 1)?.parse().ok());
    let sizes = if args.iter().any(|a| a == "--all") { vec![10_000, 100_000, 1_000_000] } else { vec![lines.unwrap_or(10_000)] };
    for (k, n) in sizes.into_iter().enumerate() {
        bench(n, k == 0);
    }
}

fn bench(lines: usize, picture: bool) {
    let text = source(lines);
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let root = ui.load_markup(r#"<box style="width: 1000; height: 700"><code-editor id="ed" language="rust" minimap style="flex-grow: 1; font-size: 13"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let ed = ui.find("ed").unwrap();
    let (w, h) = (1000.0, 700.0);
    ui.prepare_frame(w, h);
    let t = Instant::now();
    code::set_text(&mut ui, ed, &text);
    ui.prepare_frame(w, h);
    println!("--- {lines} lines ({:.1} MB): open and first frame {:.2} ms", text.len() as f64 / 1e6, ms(t));
    // the background pass: idle frames until every line is tokenized
    let t = Instant::now();
    let mut frames = 0;
    while !code::with_doc(&mut ui, ed, |d| d.hl.as_ref().is_none_or(|h| h.is_done())).unwrap() {
        ui.prepare_frame(w, h);
        frames += 1;
        if frames > 100_000 {
            break;
        }
    }
    println!("background tokenizing: {:.1} ms over {frames} idle frames", ms(t));

    ui.focus(Some(ed));
    let none = Modifiers::default();
    let ctrl = Modifiers { ctrl: true, ..none };
    let press = |ui: &mut Ui, key: Key, mods: Modifiers| {
        ui.input(Input::Key { key, pressed: true, mods });
    };
    // the caret to the middle of the text
    code::go_to_line(&mut ui, ed, lines / 2 + 10);
    ui.prepare_frame(w, h);
    let n = 200;
    let t = Instant::now();
    for _ in 0..n {
        ui.input(Input::Text("x".into()));
        ui.prepare_frame(w, h);
    }
    println!("typing in the middle: {:.3} ms per key", ms(t) / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        press(&mut ui, Key::Enter, none);
        ui.prepare_frame(w, h);
    }
    println!("Enter (a new line): {:.3} ms per key", ms(t) / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        press(&mut ui, Key::Down, none);
        ui.prepare_frame(w, h);
    }
    println!("caret down a line: {:.3} ms per key", ms(t) / n as f64);

    let r = ui.layout(ed).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + 300.0, y: r.y + 300.0 });
    let t = Instant::now();
    for i in 0..n {
        ui.input(Input::Wheel { dx: 0.0, dy: if i < n / 2 { 120.0 } else { -40.0 } });
        ui.prepare_frame(w, h);
    }
    println!("scrolling: {:.3} ms per wheel step", ms(t) / n as f64);
    let t = Instant::now();
    for _ in 0..50 {
        press(&mut ui, Key::PageDown, none);
        ui.prepare_frame(w, h);
    }
    println!("Page Down: {:.3} ms per key", ms(t) / 50.0);

    // Ctrl+D: the word "count" is on every few lines
    let at = code::with_doc(&mut ui, ed, |d| {
        let l = d.pos(d.primary_sel().head).line;
        let line = (l..d.line_count()).find(|&l| d.line(l).contains("count:")).unwrap_or(0);
        d.line_start(line) + d.line(line).find("count").unwrap_or(0)
    })
    .unwrap();
    code::set_selections(&mut ui, ed, &[(at, at)]);
    ui.prepare_frame(w, h);
    let t = Instant::now();
    for _ in 0..n {
        press(&mut ui, Key::Char('d'), ctrl);
        ui.prepare_frame(w, h);
    }
    println!("Ctrl+D: {:.3} ms per key ({} carets)", ms(t) / n as f64, code::selections(&mut ui, ed).len());
    let t = Instant::now();
    for _ in 0..20 {
        ui.input(Input::Text("y".into()));
        ui.prepare_frame(w, h);
    }
    println!("typing at {} carets: {:.3} ms per key", code::selections(&mut ui, ed).len(), ms(t) / 20.0);
    let t = Instant::now();
    press(&mut ui, Key::Char('z'), ctrl);
    ui.prepare_frame(w, h);
    println!("undo of that typing: {:.3} ms", ms(t));
    press(&mut ui, Key::Escape, none);

    let t = Instant::now();
    let found = code::find(&mut ui, ed, r"fn \w+\(", FindOptions { regex: true, case_sensitive: true, whole_word: false }).unwrap();
    ui.prepare_frame(w, h);
    println!("find a regex: {:.2} ms ({found} matches)", ms(t));
    let t = Instant::now();
    for _ in 0..n {
        ui.input(Input::Text("z".into()));
        ui.prepare_frame(w, h);
    }
    println!("typing while matches show: {:.3} ms per key", ms(t) / n as f64);

    if picture {
        code::go_to_line(&mut ui, ed, 3);
        std::fs::create_dir_all("out").ok();
        ui.render_to_image("out/code_bench.png", &renderfi::ImageOptions::new(w as u32, h as u32)).unwrap();
        println!("wrote out/code_bench.png");
    }
}
