//! D. dashboard: 4 tiles and 4 live line charts drawn with the painter.

use std::collections::VecDeque;

use bench_egui::{ACCENT, LINE, PANEL, Scenario, egui, run};
use egui::{Frame, Rect, RichText, Sense, Shape, Stroke, pos2, vec2};

const SERIES: usize = 4;
const SAMPLES: usize = 200;
const GAP: f32 = 8.0;

fn sample(s: usize, n: usize) -> f32 {
    let (s, n) = (s as f64, n as f64);
    (50.0 + 30.0 * (0.05 * n * (s + 1.0)).sin() + 10.0 * (0.31 * n + s).sin()) as f32
}

struct Dashboard {
    /// The last 200 samples of each series.
    series: Vec<VecDeque<f32>>,
    /// The next sample number.
    next: usize,
}

impl Dashboard {
    fn chart(&self, ui: &egui::Ui, rect: Rect, s: usize) {
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, PANEL);
        let y_of = |v: f32| rect.bottom() - v / 100.0 * rect.height();
        for v in [25.0, 50.0, 75.0] {
            let y = y_of(v);
            painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, LINE));
        }
        let dx = rect.width() / (SAMPLES - 1) as f32;
        let points = self.series[s].iter().enumerate().map(|(n, &v)| pos2(rect.left() + n as f32 * dx, y_of(v)));
        painter.add(Shape::line(points.collect(), Stroke::new(2.0, ACCENT)));
    }
}

impl Scenario for Dashboard {
    const NAME: &'static str = "dashboard";
    const FRAMES: usize = 600;

    fn step(&mut self, _k: usize) {
        // Frame k adds sample 200 + k; `next` starts at 200.
        for (s, values) in self.series.iter_mut().enumerate() {
            values.pop_front();
            values.push_back(sample(s, self.next));
        }
        self.next += 1;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            let tile_w = (ui.available_width() - GAP * 3.0) / 4.0;
            ui.horizontal(|ui| {
                for (s, values) in self.series.iter().enumerate() {
                    Frame::new().fill(PANEL).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                        ui.set_width(tile_w - 16.0);
                        ui.label(format!("Series {}", s + 1));
                        ui.label(RichText::new(format!("{:.1}", values.back().copied().unwrap_or(0.0))).size(24.0));
                    });
                }
            });
            let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            let w = (area.width() - GAP) / 2.0;
            let h = (area.height() - GAP) / 2.0;
            for s in 0..SERIES {
                let min = area.min + vec2((s % 2) as f32 * (w + GAP), (s / 2) as f32 * (h + GAP));
                self.chart(ui, Rect::from_min_size(min, vec2(w, h)), s);
            }
        });
    }
}

fn main() {
    let series = (0..SERIES).map(|s| (0..SAMPLES).map(|n| sample(s, n)).collect()).collect();
    run(move |_| Dashboard { series, next: SAMPLES });
}
