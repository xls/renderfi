//! B. list: 10,000 rows in a virtual list (ScrollArea::show_rows).

use bench_egui::{PANEL, Scenario, egui, hash, run};
use egui::{Label, Rect, Sense, vec2};

const ROWS: usize = 10_000;
const ROW_H: f32 = 24.0;
const STATUS: [&str; 4] = ["Open", "Closed", "Pending", "Review"];

struct List {
    offset: f32,
}

impl Scenario for List {
    const NAME: &'static str = "list";
    const FRAMES: usize = 600;

    fn step(&mut self, k: usize) {
        self.offset = k as f32 * 40.0;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("10,000 rows");
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .vertical_scroll_offset(self.offset)
                .show_rows(ui, ROW_H, ROWS, |ui, range| {
                    for i in range {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                        if i % 2 == 1 {
                            ui.painter().rect_filled(rect, 0.0, PANEL);
                        }
                        let h = hash(i);
                        let cells = [
                            (60.0, format!("{:05}", i + 1)),
                            (200.0, format!("Item {}", i + 1)),
                            (100.0, format!("{:.2}", (h % 100_000) as f64 / 100.0)),
                            (100.0, STATUS[(h % 4) as usize].to_string()),
                        ];
                        let mut x = rect.left();
                        for (w, text) in cells {
                            let cell = Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w, ROW_H));
                            bench_egui::cell(ui, cell, Label::new(text));
                            x += w;
                        }
                    }
                });
        });
    }
}

fn main() {
    run(|_| List { offset: 0.0 });
}
