//! D. dashboard: 4 tiles and 4 live line charts, one new sample per frame.

use crate::Scenario;
use renderfi::Ui;
use renderfi::canvas::Drawing;

pub const SERIES: usize = 4;
pub const POINTS: usize = 200;
const ACCENT: u32 = 0xFF4A_8CFF;
const GRID: u32 = 0xFF3A_3D44;

/// Sample `n` of series `s`.
pub fn sample(s: usize, n: usize) -> f64 {
    let (s, n) = (s as f64, n as f64);
    50.0 + 30.0 * (0.05 * n * (s + 1.0)).sin() + 10.0 * (0.31 * n + s).sin()
}

#[derive(Default)]
pub struct Dashboard {
    /// The canvas size, the same for the 4 charts (a 2 x 2 grid).
    size: (f32, f32),
    points: Vec<(f32, f32)>,
}

impl Dashboard {
    /// Show samples `last - 199 ..= last` of every series.
    fn show(&mut self, ui: &mut Ui, last: usize) {
        let (w, h) = self.size;
        let step = w / (POINTS - 1) as f32;
        for s in 0..SERIES {
            let mut d = Drawing::new();
            for g in 1..4 {
                let y = h * g as f32 / 4.0;
                d.move_to(0.0, y).line_to(w, y).stroke(GRID, 1.0);
            }
            self.points.clear();
            let first = last + 1 - POINTS;
            self.points.extend((0..POINTS).map(|i| (i as f32 * step, h - (sample(s, first + i) as f32 / 100.0) * h)));
            d.polyline(&self.points).stroke(ACCENT, 2.0);
            ui.set_drawing(&format!("c{s}"), &d);
            ui.set_data(&format!("v{s}"), format!("{:.1}", sample(s, last)));
        }
    }
}

impl Scenario for Dashboard {
    const NAME: &'static str = "dashboard";
    const FRAMES: usize = 600;

    fn markup(&self) -> String {
        let tiles: String = (0..SERIES)
            .map(|s| format!(r#"<box class="tile"><text class="muted">Series {}</text><text class="big" text={{v{s}}}/></box>"#, s + 1))
            .collect();
        let charts: String = (0..SERIES).map(|s| format!(r#"<box class="panel"><canvas id="c{s}" src="c{s}" class="grow"/></box>"#)).collect();
        format!(
            r#"<box class="app" style="padding: 12; gap: 12">
  <style>
    .tile {{ flex-direction: column; flex-grow: 1; flex-basis: 0; padding: 10 12; gap: 4; border-radius: 6; background-color: var(--panel) }}
    .muted {{ color: var(--muted) }}
    .big {{ font-size: 24 }}
    .grid {{ display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); grid-template-rows: repeat(2, minmax(0, 1fr)); gap: 12; flex-grow: 1 }}
    .panel {{ flex-direction: column; border-radius: 6; background-color: var(--panel); padding: 8 }}
  </style>
  <box class="row" style="gap: 12">{tiles}</box>
  <box class="grid">{charts}</box>
</box>"#
        )
    }

    fn setup(&mut self, ui: &mut Ui) {
        let c0 = ui.find("c0").expect("a chart");
        let size = ui.layout(c0).expect("laid out").content;
        self.size = (size.width, size.height);
        self.show(ui, POINTS - 1);
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        self.show(ui, POINTS + k);
    }
}
