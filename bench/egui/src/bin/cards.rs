//! F. cards: 500 moving cards with shadows, drawn with the painter.

use bench_egui::{H, Scenario, W, egui, run};
use egui::epaint::Shadow;
use egui::{Align2, Color32, FontId, Rect, pos2, vec2};

const CARDS: usize = 500;
const CARD_W: f32 = 120.0;
const CARD_H: f32 = 64.0;

/// hsl(h, s, l) to a color; h in degrees, s and l from 0 to 1.
fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let u = |v: f32| ((v + m) * 255.0).round() as u8;
    Color32::from_rgb(u(r), u(g), u(b))
}

struct Cards {
    k: usize,
    colors: Vec<Color32>,
    labels: Vec<String>,
}

impl Scenario for Cards {
    const NAME: &'static str = "cards";
    const FRAMES: usize = 600;

    fn step(&mut self, k: usize) {
        self.k = k;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(102) };
        let font = FontId::proportional(13.0);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bench_egui::BG)).show(ui, |ui| {
            let painter = ui.painter();
            let t = self.k as f32 / 60.0;
            let (hx, hy) = ((W - CARD_W) / 2.0, (H - CARD_H) / 2.0);
            for i in 0..CARDS {
                let fi = i as f32;
                let x = hx + hx * (t * (0.5 + (i % 7) as f32 * 0.1) + fi).sin();
                let y = hy + hy * (t * (0.4 + (i % 5) as f32 * 0.1) + fi * 1.3).cos();
                let rect = Rect::from_min_size(pos2(x, y), vec2(CARD_W, CARD_H));
                painter.add(shadow.as_shape(rect, 8.0));
                painter.rect_filled(rect, 8.0, self.colors[i]);
                painter.text(rect.center(), Align2::CENTER_CENTER, &self.labels[i], font.clone(), Color32::WHITE);
            }
        });
    }
}

fn main() {
    let colors = (0..CARDS).map(|i| hsl(((i * 37) % 360) as f32, 0.55, 0.45)).collect();
    let labels = (0..CARDS).map(|i| format!("Card {i}")).collect();
    run(move |_| Cards { k: 0, colors, labels });
}
