//! vterm without a window: feed canned program output and write PNGs.
//!
//!   cargo run --release -p vterm --example headless
//!
//! Writes out/vterm-vim.png (a vim-like program on the alternate screen)
//! and out/vterm.png (the shell session after leaving it, with a selection),
//! and out/vterm-images.png (images by the kitty, iTerm2 and sixel protocols).

use renderfi::Ui;
use rf_term::selection::{Point, Selection};
use vterm::{Vterm, demo};

fn main() {
    let (w, h, scale) = (1000u32, 600u32, 1.0f32);
    let mut ui = Ui::with_threads(0);
    // emoji and other scripts come from the fonts of the system
    ui.enable_system_fonts();
    let mut vt = Vterm::new(&mut ui, w as f32, h as f32);
    let (cols, rows) = vt.size();
    println!("{cols}x{rows} cells, cell {:?}", vt.view.metrics());
    std::fs::create_dir_all("out").expect("out/");

    vt.feed(&demo::shell_session());
    vt.feed(&demo::vim_screen(cols, rows));
    vt.sync(&mut ui);
    ui.render_to_image("out/vterm-vim.png", &renderfi::ImageOptions { scale, ..renderfi::ImageOptions::new(w, h) }).expect("write png");

    vt.feed(&demo::vim_exit());
    // select from "Cargo.toml" to the end of the next line
    let n = vt.term.screen.line_number(1);
    let mut sel = Selection::new(Point { line: n, col: 39 });
    sel.head = Point { line: n + 1, col: 20 };
    vt.selection = Some(sel);
    let stats = vt.sync(&mut ui);
    let st = ui.render_to_image("out/vterm.png", &renderfi::ImageOptions { scale, ..renderfi::ImageOptions::new(w, h) }).expect("write png");
    println!("selected: {:?}", vt.selected_text());
    println!("rows changed {}, layout {} us, display list {} us, render {} us", stats.rows_changed, st.layout_micros, st.display_list_micros, st.render_micros);
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}");
    }

    // images: one per protocol, next to text
    let mut ui = Ui::with_threads(0);
    ui.enable_system_fonts();
    let mut vt = Vterm::new(&mut ui, w as f32, h as f32);
    vt.feed(&demo::images_session(200, 120));
    vt.finish_images(&mut ui, w as f32, h as f32);
    ui.render_to_image("out/vterm-images.png", &renderfi::ImageOptions { scale, ..renderfi::ImageOptions::new(w, h) }).expect("write png");
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}");
    }
    println!("wrote out/vterm.png, out/vterm-vim.png and out/vterm-images.png");
}
