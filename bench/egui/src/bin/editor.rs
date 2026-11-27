//! E. editor: 100,000 lines in TextEdit::multiline, typing at the caret.

use bench_egui::{Scenario, egui, run};
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Id, TextEdit, TextStyle};

const LINES: usize = 100_000;
const START_LINE: usize = 50_000;
const TYPED: &[u8] = b"hello world ";

struct Editor {
    text: String,
    /// Caret as a char index. The text is ASCII, so it is also a byte index.
    caret: usize,
    /// Set the caret and the scroll offset in the next frame.
    move_caret: bool,
    first: bool,
}

const EDITOR_ID: &str = "editor";

impl Scenario for Editor {
    const NAME: &'static str = "editor";
    const FRAMES: usize = 600;

    fn step(&mut self, k: usize) {
        let c = if k % 40 == 39 { '\n' } else { TYPED[k % TYPED.len()] as char };
        self.text.insert(self.caret, c);
        self.caret += 1;
        self.move_caret = true;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let id = Id::unique(EDITOR_ID);
        if self.move_caret {
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(self.caret))));
            TextEdit::store_state(ui.ctx(), id, state);
            self.move_caret = false;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            let mut area = egui::ScrollArea::both().auto_shrink(false);
            if self.first {
                // Scroll line 50,000 into view, a bit below the top.
                let row = ui.text_style_height(&TextStyle::Monospace);
                area = area.vertical_scroll_offset(((START_LINE - 1) as f32 - 10.0) * row);
            }
            // The default layouter, without wrapping.
            let font = TextStyle::Monospace.resolve(ui.style());
            let color = ui.visuals().text_color();
            let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap_width: f32| {
                let job = LayoutJob::simple(buf.as_str().to_owned(), font.clone(), color, f32::INFINITY);
                ui.fonts_mut(|f| f.layout_job(job))
            };
            area.show(ui, |ui| {
                let response = ui.add(
                    TextEdit::multiline(&mut self.text)
                        .id(id)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .frame(egui::Frame::NONE)
                        .layouter(&mut layouter),
                );
                if self.first {
                    response.request_focus();
                    self.first = false;
                }
            });
        });
    }
}

fn main() {
    let mut text = String::with_capacity(LINES * 96);
    for i in 1..=LINES {
        if i > 1 {
            text.push('\n');
        }
        text.push_str(&format!(
            "{i:06}  The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs."
        ));
    }
    let caret = text.match_indices('\n').nth(START_LINE - 2).map_or(0, |(at, _)| at + 1);
    run(move |_| Editor { text, caret, move_caret: true, first: true });
}
