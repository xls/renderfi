//! E. editor: typing in the middle of 100,000 lines.

use crate::Scenario;
use renderfi::{Input, Key, Modifiers, Ui};
use rf_widgets::code;

pub const LINES: usize = 100_000;
const TYPED: &[u8; 12] = b"hello world ";

/// The text of SCENARIOS.md.
pub fn text() -> String {
    let mut s = String::with_capacity(LINES * 96);
    for i in 1..=LINES {
        if i > 1 {
            s.push('\n');
        }
        s.push_str(&format!("{i:06}  The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs."));
    }
    s
}

pub struct Editor;

impl Scenario for Editor {
    const NAME: &'static str = "editor";
    const FRAMES: usize = 600;
    const WIDGETS: bool = true;

    fn markup(&self) -> String {
        r#"<box class="app">
  <style> .ed { flex-grow: 1; font-size: 13; background-color: var(--bg) } </style>
  <code-editor id="ed" line-numbers="false" class="ed"/>
</box>"#
            .into()
    }

    fn setup(&mut self, ui: &mut Ui) {
        let ed = ui.find("ed").expect("the editor");
        code::set_text(ui, ed, &text());
        code::go_to_line(ui, ed, LINES / 2 - 1); // line 50,000 (lines count from 0 here)
        ui.focus(Some(ed));
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        // typed keys go to the focused editor through the normal input path
        if k % 40 == 39 {
            ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
        } else {
            let c = TYPED[k % TYPED.len()] as char;
            ui.input(Input::Text(c.to_string()));
        }
    }
}
