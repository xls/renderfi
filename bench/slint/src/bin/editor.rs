include!(concat!(env!("OUT_DIR"), "/editor.rs"));

use slint::platform::WindowEvent;

const LINES: usize = 100_000;
const TAIL: &str = "  The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.";
const TYPED: &[u8; 12] = b"hello world ";

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();

    let mut text = String::with_capacity(LINES * (6 + TAIL.len() + 1) + 4096);
    let mut caret = 0;
    for i in 1..=LINES {
        if i == 50_000 {
            caret = text.len();
        }
        use std::fmt::Write;
        let _ = write!(text, "{i:06}{TAIL}");
        if i < LINES {
            text.push('\n');
        }
    }
    app.set_content(text.as_str().into());
    app.invoke_focus_editor();
    app.invoke_set_caret(caret as i32);

    // Default: a key event to the focused TextEdit, sent through the app's
    // own Window (not the desktop). Slint inserts the character at the caret.
    // BENCH_EDITOR_SET_TEXT=1: set the whole text property again instead.
    let set_text = std::env::var("BENCH_EDITOR_SET_TEXT").is_ok_and(|v| v == "1");
    let debug = std::env::var_os("BENCH_DEBUG").is_some();
    let start = caret;
    let weak = app.as_weak();
    bench_slint::run(&app, 600, move |k| {
        let c = if k % 40 == 39 { '\n' } else { TYPED[k % 12] as char };
        let app = weak.unwrap();
        if set_text {
            text.insert(caret, c);
            caret += 1;
            app.set_content(text.as_str().into());
            app.invoke_set_caret(caret as i32);
        } else {
            let s: slint::SharedString = c.into();
            app.window().dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
            app.window().dispatch_event(WindowEvent::KeyReleased { text: s });
        }
        if debug {
            let t = app.get_content();
            eprintln!("len {} at caret: {:?}", t.len(), &t[start..start + 24]);
        }
    });
}
