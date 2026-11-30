//! Colour emoji, grapheme clusters and system fonts in rich text:
//!
//!   cargo run --release -p renderfi --example emoji
//!
//! Writes out/emoji.png. The emoji, the CJK and Arabic text and the named
//! families come from the fonts of this system (`Ui::enable_system_fonts`);
//! on a machine without them the missing glyphs show as boxes.

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};

const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";

fn main() {
    let mut ui = Ui::new();
    let t0 = rf_util::time::Instant::now();
    ui.enable_system_fonts();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; padding: 24; gap: 10; background-color: #1d1f23; color: #d8dbe0; font-size: 15">
                 <style>
                   .title { font-size: 26 }
                   .dim { color: #8b93a1; font-size: 12 }
                   .big { font-size: 40 }
                   .row { gap: 24; align-items: center }
                   .serif { font-family: "Noto Serif", serif; font-size: 18 }
                   .card { background-color: #f3f1ec; color: #20242b; padding: 10 14; border-radius: 8; flex-direction: column; gap: 6 }
                   .faded { opacity: 0.45 }
                   textarea { width: 420; height: 58; font-size: 18; padding: 6 8; border-width: 1; border-color: #4a90ff; border-radius: 6;
                              background-color: #15171b }
                   code { color: #2a6fd6 }
                   .b { font-weight: bold }
                   .i { font-style: italic }
                   .bi { font-weight: bold; font-style: italic }
                 </style>
                 <text class="title">Emoji 😀 in <b>rich text</b> 🎉 with <i>system fonts</i></text>
                 <text>Mixed in a line: build passed ✅, 3 warnings ⚠️, coffee ☕ time. A heart as text ❤︎ and as emoji ❤️.</text>
                 <text class="dim">Sequences are one glyph and one caret stop each (ZWJ families, skin tones, flags, keycaps):</text>
                 <box class="row">
                   <text class="big">👨‍👩‍👧‍👦 👩‍💻 🏳️‍🌈 👍🏻👍🏽👍🏿 🇩🇪🇯🇵🇧🇷 1️⃣2️⃣#️⃣</text>
                 </box>
                 <text>Sizes: <span style="font-size: 11">small 🚀</span> <span style="font-size: 20">medium 🚀</span> <span style="font-size: 32">large 🚀</span>
                   <span class="faded">faded 🚀🌈</span></text>
                 <text>Other scripts fall back per character: 日本語のテキスト, 한국어, 中文, Ελληνικά, кириллица, العربية, עברית, ไทย, हिन्दी.</text>
                 <box class="card">
                   <text class="serif">A named family: <b>Noto Serif bold</b>, <i>italic</i>, <span class="bi">bold italic</span> 🙂</text>
                   <text>Faces: <b>bold</b>, <i>italic</i>, <span class="bi">bold italic</span>, <code>mono</code>, <code class="b">mono bold</code>, <code class="i">mono italic</code></text>
                 </box>
                 <text class="dim">A text area: the caret moved right three times from the start (over "a", a family, a flag):</text>
                 <textarea id="area"></textarea>
               </box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    // the first layout reads the list of installed fonts and opens the fonts it needs
    let t1 = rf_util::time::Instant::now();
    ui.update(760.0, 470.0);
    println!("first layout: {:.1} ms (reads the font list, opens the fallback fonts)", t1.elapsed().as_secs_f64() * 1000.0);

    // type into the text area, then step the caret over whole clusters
    let area = ui.find("area").expect("the textarea");
    let rect = ui.layout(area).expect("layout").rect;
    let (x, y) = (rect.x + 10.0, rect.y + 10.0);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    ui.input(Input::Text(format!("a{FAMILY}\u{1F1E9}\u{1F1EA}\u{1F44D}\u{1F3FD} caret steps over clusters").as_str().into()));
    ui.input(Input::Key { key: Key::Home, pressed: true, mods: Modifiers::default() });
    for _ in 0..3 {
        ui.input(Input::Key { key: Key::Right, pressed: true, mods: Modifiers::default() });
    }
    let (_, caret, _) = ui.selection().expect("editing");
    println!("caret at byte {caret} after 3 steps (a = 1 byte, the family = {} bytes, the flag = 8 bytes)", FAMILY.len());

    std::fs::create_dir_all("out").ok();
    let stats = ui.render_to_image("out/emoji.png", &renderfi::ImageOptions::new(760, 470)).unwrap();
    println!("first frame with system fonts: {:.1} ms in all (the first render draws every glyph once: {} us)", t0.elapsed().as_secs_f64() * 1000.0, stats.render_micros);
    let t2 = rf_util::time::Instant::now();
    ui.set(area, "width", 421.0f32).unwrap();
    let again = ui.render(760, 470, 1.0);
    println!("a later frame: {:.1} ms ({}x{})", t2.elapsed().as_secs_f64() * 1000.0, again.width(), again.height());
    if let Some(index) = ui.fonts().system_index() {
        println!("{} installed faces known", index.faces().len());
    }
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}");
    }
    println!("wrote out/emoji.png");
}
