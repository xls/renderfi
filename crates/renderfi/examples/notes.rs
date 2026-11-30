//! A multi-line text field (`textarea`) with text, a selection and the
//! caret, then timings of a 10,000-line textarea (`--lines N` for another
//! size, `--all` for 10,000, 100,000 and 1,000,000 lines):
//!   cargo run --release -p renderfi --example notes [-- out.png] [--all]
use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_util::time::Instant;

const TEXT: &str = "Shopping\n\
- oat milk, coffee beans and bread\n\
- something for the weekend: a cake?\n\
\n\
Ideas\n\
A textarea keeps its line breaks, wraps long lines to its width, and scrolls to keep the caret in view. \
Up and Down keep the column, Home and End go to the ends of the visual line, and Ctrl+Z takes back a whole run of typing.\n\
\n\
Tabs\tare\tkept\ttoo.";

fn main() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column; padding: 20; gap: 10; background-color: #1d1f23; color: #d8dbe0">
                 <style>
                   textarea { width: 460; height: 230; padding: 8 14 8 10; border-width: 1; border-color: #3a3f48;
                              border-radius: 6; background-color: #15171a; font-size: 14; line-height: 1.45; cursor: text }
                   textarea:focus { border-color: #2f6fd6 }
                 </style>
                 <text style="font-size: 18; font-weight: bold">Notes</text>
                 <textarea id="notes" placeholder="Write something" on-change="changed" tab-inserts/>
                 <text style="font-size: 12; color: #8a909a">Enter makes a new line, Ctrl+Enter submits.</text>
               </box>"#,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    let notes = ui.find("notes").unwrap();
    ui.set(notes, "text", TEXT).unwrap();
    let (w, h) = (500.0, 320.0);
    ui.update(w, h);

    // click into the field, then select from the second list item over a few lines
    let none = Modifiers::default();
    let shift = Modifiers { shift: true, ..none };
    let r = ui.layout(notes).unwrap().content;
    ui.input(Input::PointerDown { x: r.x + 4.0, y: r.y + 4.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerUp { x: r.x + 4.0, y: r.y + 4.0, button: PointerButton::Primary });
    let press = |ui: &mut Ui, key: Key, mods: Modifiers| {
        ui.input(Input::Key { key, pressed: true, mods });
    };
    press(&mut ui, Key::Down, none);
    press(&mut ui, Key::Down, none);
    for _ in 0..4 {
        press(&mut ui, Key::Right, none);
    }
    for _ in 0..3 {
        press(&mut ui, Key::Down, shift);
    }
    press(&mut ui, Key::End, shift);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.iter().find(|a| a.ends_with(".png")).cloned().unwrap_or_else(|| {
        std::fs::create_dir_all("out").ok();
        "out/notes.png".into()
    });
    ui.render_to_image(&out, &renderfi::ImageOptions { scale: 2.0, ..renderfi::ImageOptions::new(w as u32, h as u32) }).unwrap();
    for warning in ui.take_warnings() {
        println!("warning: {warning}");
    }
    println!("wrote {out}");
    let lines = args.iter().position(|a| a == "--lines").and_then(|i| args.get(i + 1)?.parse().ok());
    let sizes = if args.iter().any(|a| a == "--all") { vec![10_000, 100_000, 1_000_000] } else { vec![lines.unwrap_or(10_000)] };
    for n in sizes {
        bench(n);
    }
}

/// Timings of a textarea of `lines` lines (update + display list, no pixels).
fn bench(lines: usize) {
    println!("--- {lines} lines");
    let mut text = String::new();
    for i in 0..lines {
        if i % 10 == 0 {
            text.push_str("A longer line that wraps: the quick brown fox jumps over the lazy dog, again and again, until the line is much wider than the field.");
        } else {
            text.push_str(&format!("Line {i}: some notes about this and that."));
        }
        text.push('\n');
    }
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let area = ui.add(Some(root), "textarea", "width: 780; height: 580; font-size: 14").unwrap();
    ui.set(area, "text", text.as_str()).unwrap();
    ui.set_root(root).unwrap();
    let (w, h) = (800.0, 600.0);
    let t = Instant::now();
    ui.prepare_frame(w, h);
    println!("{lines} lines ({} KB): first layout {:.2} ms", text.len() / 1024, ms(t));

    ui.focus(Some(area));
    let none = Modifiers::default();
    let ctrl = Modifiers { ctrl: true, ..none };
    let press = |ui: &mut Ui, key: Key, mods: Modifiers| {
        ui.input(Input::Key { key, pressed: true, mods });
    };
    press(&mut ui, Key::End, ctrl);
    ui.prepare_frame(w, h);
    let n = 200;
    let t = Instant::now();
    let (mut layout, mut text_layout, mut paint) = (0, 0, 0);
    for _ in 0..n {
        ui.input(Input::Text("x".into()));
        ui.prepare_frame(w, h);
        let st = ui.stats();
        (layout, text_layout, paint) = (layout + st.layout_micros, text_layout + st.text_micros, paint + st.display_list_micros);
    }
    let per = |us: u128| us as f64 / 1000.0 / n as f64;
    println!(
        "typing at the end: {:.3} ms per key (layout {:.3}, of it text {:.3}; display list {:.3})",
        ms(t) / n as f64,
        per(layout),
        per(text_layout),
        per(paint)
    );

    press(&mut ui, Key::Home, ctrl);
    ui.prepare_frame(w, h);
    let t = Instant::now();
    for _ in 0..n {
        press(&mut ui, Key::Down, none);
        ui.prepare_frame(w, h);
    }
    println!("caret down a line: {:.3} ms per key", ms(t) / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        ui.input(Input::Text("y".into()));
        ui.prepare_frame(w, h);
    }
    println!("typing in the middle: {:.3} ms per key", ms(t) / n as f64);

    let r = ui.layout(area).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + 100.0, y: r.y + 100.0 });
    let t = Instant::now();
    for i in 0..n {
        ui.input(Input::Wheel { dx: 0.0, dy: if i < n / 2 { 120.0 } else { -40.0 } });
        ui.prepare_frame(w, h);
    }
    println!("scrolling: {:.3} ms per wheel step", ms(t) / n as f64);

    let t = Instant::now();
    press(&mut ui, Key::Char('a'), ctrl);
    let commands = ui.prepare_frame(w, h).0.len();
    println!("select all: {:.3} ms ({commands} draw commands)", ms(t));

    let t = Instant::now();
    ui.input(Input::Text("gone".into()));
    ui.prepare_frame(w, h);
    println!("typing over all of it: {:.3} ms", ms(t));
    let t = Instant::now();
    press(&mut ui, Key::Char('z'), ctrl);
    ui.prepare_frame(w, h);
    println!("undo (back to {lines} lines): {:.3} ms", ms(t));
    let t = Instant::now();
    press(&mut ui, Key::Char('z'), Modifiers { shift: true, ..ctrl });
    press(&mut ui, Key::Char('z'), ctrl);
    press(&mut ui, Key::End, ctrl);
    ui.prepare_frame(w, h);
    let t2 = Instant::now();
    for _ in 0..n {
        ui.input(Input::Text("u".into()));
        press(&mut ui, Key::Char('z'), ctrl);
        ui.prepare_frame(w, h);
    }
    println!("redo + undo of all: {:.3} ms; type a key and undo it: {:.3} ms", ms(t) - ms(t2), ms(t2) / n as f64);

    let t = Instant::now();
    let mut s = renderfi::Surface::new(800, 600);
    ui.render_into(&mut s, 1.0);
    println!("CPU render of the view: {:.2} ms", ms(t));
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
