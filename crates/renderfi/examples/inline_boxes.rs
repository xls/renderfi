//! Boxes and icons that flow in text (HTML inline-block):
//!   cargo run --release -p renderfi --example inline_boxes [-- out.png]
use renderfi::Ui;

const OK: &str = "<svg viewBox='0 0 12 12'><circle cx='6' cy='6' r='5.5' fill='currentColor'/><path d='M3 6.2 L5.2 8.4 L9 4' stroke='#10141a' stroke-width='1.6' fill='none'/></svg>";

fn main() {
    let mut ui = Ui::new();
    ui.add_svg("ok", OK).unwrap();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column; padding: 24; gap: 14; background-color: #1d1f23; color: #d8dbe0">
                 <style>
                   text { font-size: 15 }
                   .kbd { display: inline-block; padding: 1 5; margin: 0 1; border-width: 1; border-color: #5a606b;
                          border-radius: 4; background-color: #2b2f36; font-size: 12; font-family: mono }
                   .btn { padding: 3 10; border-radius: 5; background-color: #2f6fd6; color: #ffffff }
                   .tag { display: inline-block; padding: 0 6; border-radius: 8; background-color: #3a2f52; color: #c9b4ff; font-size: 11 }
                   .ok { width: 12; height: 12; color: #5fd38d }
                   .note { width: 330; line-height: 1.5 }
                   .bar { width: 10; background-color: #d6a02f }
                   .line { background-color: #24272d }
                 </style>
                 <text>Press <box class="kbd">Ctrl</box> + <box class="kbd">S</box> to save, or click
                   <box class="btn" on-click="save"><text>Save</text></box>.</text>
                 <text>Status <svg class="ok" src="ok"/> fine, <svg class="ok" src="ok" style="vertical-align: middle"/> middle</text>
                 <text class="note">A narrow paragraph wraps around its boxes: <box class="tag">alpha</box>
                   <box class="tag">beta</box> <box class="tag">gamma</box> are whole words, and
                   <box class="btn"><text><svg class="ok" src="ok" style="color: #ffffff; vertical-align: middle"/> Done</text></box>
                   is a button with an icon in its own text. <b>Bold</b> and <code>code</code> still work.</text>
                 <text class="line">A tall box grows its line:
                   <box class="bar" style="height: 34"/> baseline,
                   <box class="bar" style="height: 34; vertical-align: middle"/> middle,
                   <box class="bar" style="height: 34; vertical-align: top"/> top,
                   <box class="bar" style="height: 20; vertical-align: bottom"/> bottom.</text>
               </box>"#,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    let out = std::env::args().nth(1).unwrap_or_else(|| {
        std::fs::create_dir_all("out").ok();
        "out/inline_boxes.png".into()
    });
    ui.render_to_image(&out, &renderfi::ImageOptions { scale: 2.0, ..renderfi::ImageOptions::new(600, 330) }).unwrap();
    for w in ui.take_warnings() {
        println!("warning: {w}");
    }
    println!("wrote {out}");
}
