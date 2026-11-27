//! A. hello: a title, a button and a label.

use bench_egui::{Scenario, egui, run};

struct Hello {
    clicks: usize,
}

impl Scenario for Hello {
    const NAME: &'static str = "hello";
    const FRAMES: usize = 300;

    fn step(&mut self, k: usize) {
        self.clicks = k;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(24.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            ui.label(egui::RichText::new("Hello, world").size(24.0).strong());
            if ui.button("Click me").clicked() {
                self.clicks += 1;
            }
            ui.label(format!("Clicked {} times", self.clicks));
        });
    }
}

fn main() {
    run(|_| Hello { clicks: 0 });
}
