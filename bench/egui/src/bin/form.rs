//! C. form: 50 text fields with validation and a Submit button.

use bench_egui::{ERROR, Scenario, cell, egui, run};
use egui::{Label, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, pos2, vec2};

const FIELDS: usize = 50;
const ROW_H: f32 = 24.0;
const GAP: f32 = 3.0;
const INITIAL: [&str; 5] = ["Alice", "a@b.co", "42", "abcd", "short"];
const INVALID: [&str; 5] = ["", "nope", "500", "ab", "this is far too long"];

/// The error text for field `j` with `value`, or "" when it is valid.
fn validate(j: usize, value: &str) -> &'static str {
    match j % 5 {
        0 if value.is_empty() => "Required",
        1 if !value.find('@').is_some_and(|at| value[at + 1..].contains('.')) => "Invalid email",
        2 if !value.parse::<i64>().is_ok_and(|n| (0..=120).contains(&n)) => "0 to 120",
        3 if value.chars().count() < 3 => "At least 3 characters",
        4 if value.chars().count() > 10 => "At most 10 characters",
        _ => "",
    }
}

struct Form {
    values: Vec<String>,
    errors: Vec<&'static str>,
}

impl Form {
    fn field(&mut self, ui: &mut egui::Ui, j: usize, x: f32, y: f32) {
        let label = Rect::from_min_size(pos2(x, y), vec2(90.0, ROW_H));
        cell(ui, label, Label::new(format!("Field {}", j + 1)));

        let input = Rect::from_min_size(pos2(x + 90.0, y), vec2(200.0, ROW_H));
        let edit = TextEdit::singleline(&mut self.values[j]).desired_width(200.0).min_size(vec2(200.0, ROW_H));
        if ui.put(input, edit).changed() {
            self.errors[j] = validate(j, &self.values[j]);
        }
        if !self.errors[j].is_empty() {
            ui.painter().rect_stroke(input, 2.0, Stroke::new(1.0, ERROR), StrokeKind::Inside);
        }

        let error = Rect::from_min_size(pos2(x + 296.0, y), vec2(150.0, ROW_H));
        cell(ui, error, Label::new(RichText::new(self.errors[j]).color(ERROR)));
    }
}

impl Scenario for Form {
    const NAME: &'static str = "form";
    const FRAMES: usize = 600;

    fn step(&mut self, k: usize) {
        let j = k % FIELDS;
        let table = if (k / FIELDS) % 2 == 0 { INVALID } else { INITIAL };
        self.values[j] = table[j % 5].to_string();
        // What the input's change handler does.
        self.errors[j] = validate(j, &self.values[j]);
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Form");
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0 * (ROW_H + GAP)), Sense::hover());
            for j in 0..FIELDS {
                let x = area.left() + if j < 25 { 0.0 } else { 460.0 };
                let y = area.top() + (j % 25) as f32 * (ROW_H + GAP);
                self.field(ui, j, x, y);
            }
            let valid = self.errors.iter().all(|e| e.is_empty());
            ui.add_enabled(valid, egui::Button::new("Submit"));
        });
    }
}

fn main() {
    let values: Vec<String> = (0..FIELDS).map(|j| INITIAL[j % 5].to_string()).collect();
    let errors = values.iter().enumerate().map(|(j, v)| validate(j, v)).collect();
    run(move |_| Form { values, errors });
}
