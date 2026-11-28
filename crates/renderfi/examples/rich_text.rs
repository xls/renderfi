//! Rich text from markup: cargo run --release -p renderfi --example rich_text
use renderfi::Ui;

fn main() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column; padding: 24; gap: 12; background-color: #1d1f23; color: #d8dbe0">
                 <style>
                   .title { font-size: 26 }
                   .warn { color: #ffa040 }
                   code { color: #8ec5ff }
                   .note { width: 420; line-height: 1.4 }
                 </style>
                 <text class="title">Rich <b>text</b> in <span class="warn">renderfi</span></text>
                 <text class="note">Spans are nodes, so they get <b>CSS</b>, <span class="warn">hover states</span> and
                   reflection like everything else. Call <code>ui.set_data("x", 1)</code> to update bound text.
                   Ligatures like office and fly come from the font.</text>
               </box>"#,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    std::fs::create_dir_all("out").ok();
    ui.render_to_image("out/rich_text.png", &renderfi::ImageOptions::new(560, 230)).unwrap();
    println!("wrote out/rich_text.png");
}
