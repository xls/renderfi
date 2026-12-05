//! Frame cost of a full-screen terminal update, without a window.
//!
//!   cargo run --release -p vterm --example vterm_bench
//!
//! A 200x60 terminal. Each frame feeds output that changes every row (like
//! `seq 1 100000`), then measures: parsing, syncing the nodes, layout,
//! the display list and a CPU render. Also: a frame where nothing changed,
//! one changed line (typing), and a colorful full screen.

use renderfi::{Surface, Ui};
use renderfi::time::Instant;
use vterm::Vterm;

const COLS: usize = 200;
const ROWS: usize = 60;
const FRAMES: usize = 200;

struct Times {
    feed: f64,
    sync: f64,
    layout: f64,
    list: f64,
    render: f64,
    /// Sums of the layout parts: style, flex, text (microseconds).
    parts: (f64, f64, f64),
    nodes: usize,
}

fn main() {
    let mut ui = Ui::with_threads(0);
    // find the window size for 200x60 cells
    let mut vt = Vterm::new(&mut ui, 800.0, 600.0);
    let m = vt.view.metrics().unwrap();
    // whole pixels, so the window and the surface agree on the size
    let (w, h) = ((COLS as f32 * m.cell_w + 16.5).ceil(), (ROWS as f32 * m.cell_h + 12.5).ceil());
    vt.resize(&mut ui, w, h);
    assert_eq!(vt.size(), (COLS, ROWS), "window {w}x{h}");
    println!("{COLS}x{ROWS} cells, {w}x{h} px, cell {:.2}x{}", m.cell_w, m.cell_h);
    let mut surface = Surface::new(w as u32, h as u32);

    // seq: every frame scrolls 60 new numbered lines in
    let mut n = 0u64;
    let seq = |n: &mut u64| {
        let mut s = String::new();
        for _ in 0..ROWS {
            *n += 1;
            s += &format!("{n}\r\n");
        }
        s.into_bytes()
    };
    let t = run(&mut ui, &mut vt, &mut surface, w, h, |_| seq(&mut n));
    report("seq (all rows change, short lines)", &t);

    // long lines of plain text: 200 characters per row
    let mut k = 0u64;
    let full = |k: &mut u64| {
        let mut s = String::new();
        for _ in 0..ROWS {
            *k += 1;
            let line = format!("{k:08} the quick brown fox jumps over the lazy dog ");
            s += &line.repeat(4)[..COLS];
            s += "\r\n";
        }
        s.into_bytes()
    };
    let t = run(&mut ui, &mut vt, &mut surface, w, h, |_| full(&mut k));
    report("full lines (200 chars per row, all rows change)", &t);

    // colorful: a new color every 4 characters (50 spans per row)
    let mut c = 0u64;
    let colorful = |c: &mut u64| {
        let mut s = String::new();
        for _ in 0..ROWS {
            *c += 1;
            for i in 0..COLS / 4 {
                s += &format!("\x1b[38;5;{}m{:04}", (*c as usize + i) % 216 + 16, (*c as usize * 7 + i) % 10000);
            }
            s += "\x1b[0m\r\n";
        }
        s.into_bytes()
    };
    let t = run(&mut ui, &mut vt, &mut surface, w, h, |_| colorful(&mut c));
    report("colorful (50 color runs per row, all rows change)", &t);

    // one line changes (typing at a prompt)
    let t = run(&mut ui, &mut vt, &mut surface, w, h, |i| if i % 2 == 0 { b"x".to_vec() } else { b"\x08 \x08".to_vec() });
    report("typing (one row changes)", &t);

    // nothing changes
    let t = run(&mut ui, &mut vt, &mut surface, w, h, |_| Vec::new());
    report("idle (nothing changes)", &t);

    // throughput of the parser and screen alone
    let mut big = Vec::new();
    for i in 0..100_000 {
        big.extend_from_slice(format!("{i}\r\n").as_bytes());
    }
    let mut t2 = rf_term::Terminal::new(COLS, ROWS, 10_000);
    let t0 = Instant::now();
    t2.feed(&big);
    let s = t0.elapsed().as_secs_f64();
    println!("parse+screen: seq 1 100000 ({} KB) in {:.2} ms ({:.0} MB/s)", big.len() / 1024, s * 1e3, big.len() as f64 / s / 1e6);
}

fn run(ui: &mut Ui, vt: &mut Vterm, surface: &mut Surface, w: f32, h: f32, mut input: impl FnMut(usize) -> Vec<u8>) -> Times {
    let mut t = Times { feed: 0.0, sync: 0.0, layout: 0.0, list: 0.0, render: 0.0, parts: (0.0, 0.0, 0.0), nodes: 0 };
    // warm up (text caches, glyph caches)
    for i in 0..10 {
        vt.feed(&input(i));
        vt.sync(ui);
        ui.render_into(surface, 1.0);
    }
    for i in 0..FRAMES {
        let bytes = input(i);
        let t0 = Instant::now();
        vt.feed(&bytes);
        let t1 = Instant::now();
        vt.sync(ui);
        let t2 = Instant::now();
        ui.update(w, h);
        let t3 = Instant::now();
        let st = ui.stats();
        t.parts.0 += st.style_micros as f64;
        t.parts.1 += st.flex_micros as f64;
        t.parts.2 += st.text_micros as f64;
        t.nodes = st.nodes;
        ui.display_list();
        let t4 = Instant::now();
        ui.render_into(surface, 1.0);
        let t5 = Instant::now();
        t.feed += (t1 - t0).as_secs_f64();
        t.sync += (t2 - t1).as_secs_f64();
        t.layout += (t3 - t2).as_secs_f64();
        t.list += (t4 - t3).as_secs_f64();
        t.render += (t5 - t4).as_secs_f64();
    }
    t
}

fn report(name: &str, t: &Times) {
    let ms = |v: f64| v / FRAMES as f64 * 1e3;
    let ui = ms(t.feed) + ms(t.sync) + ms(t.layout) + ms(t.list);
    println!(
        "{name}:\n  per frame: parse {:.3} ms, sync {:.3} ms, layout {:.3} ms, display list {:.3} ms => UI CPU {:.3} ms; CPU render {:.3} ms",
        ms(t.feed),
        ms(t.sync),
        ms(t.layout),
        ms(t.list),
        ui,
        ms(t.render)
    );
    let us = |v: f64| v / FRAMES as f64;
    println!("  layout parts: style {:.0} us, flex {:.0} us, text {:.0} us; {} nodes", us(t.parts.0), us(t.parts.1), us(t.parts.2), t.nodes);
}
