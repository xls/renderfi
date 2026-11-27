//! F. cards: 500 cards with shadows, each moved every frame.

use crate::{H, Scenario, W};
use renderfi::{NodeId, Ui};

pub const CARDS: usize = 500;
const CW: f32 = 120.0;
const CH: f32 = 64.0;

/// The place of card `i` at frame `k`.
pub fn place(i: usize, k: usize) -> (f32, f32) {
    let t = k as f32 / 60.0;
    let (hx, hy) = ((W - CW) / 2.0, (H - CH) / 2.0);
    let fi = i as f32;
    let x = hx + hx * (t * (0.5 + (i % 7) as f32 * 0.1) + fi).sin();
    let y = hy + hy * (t * (0.4 + (i % 5) as f32 * 0.1) + fi * 1.3).cos();
    (x, y)
}

/// `hsl(h, 55%, 45%)` as `#rrggbb`.
fn hsl(h: f32) -> String {
    let (s, l) = (0.55, 0.45);
    let c = (1.0 - (2.0 * l - 1.0f32).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let byte = |v: f32| ((v + m) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

#[derive(Default)]
pub struct Cards {
    cards: Vec<NodeId>,
}

impl Cards {
    fn move_all(&self, ui: &mut Ui, k: usize) {
        for (i, &card) in self.cards.iter().enumerate() {
            let (x, y) = place(i, k);
            // a transform moves the card without a new layout
            ui.set(card, "transform", format!("translate({x:.2}, {y:.2})").as_str()).unwrap();
        }
    }
}

impl Scenario for Cards {
    const NAME: &'static str = "cards";
    const FRAMES: usize = 600;

    fn markup(&self) -> String {
        let cards: String = (0..CARDS)
            .map(|i| format!(r#"<box class="card" style="background-color: {}"><text>Card {i}</text></box>"#, hsl(((i * 37) % 360) as f32)))
            .collect();
        format!(
            r#"<box class="app">
  <style>
    .card {{ position: absolute; left: 0; top: 0; width: {CW}; height: {CH}; border-radius: 8; justify-content: center; align-items: center;
             color: #ffffff; box-shadow: 0 4 12 rgba(0, 0, 0, 0.4) }}
  </style>
  {cards}
</box>"#
        )
    }

    fn setup(&mut self, ui: &mut Ui) {
        self.cards = ui.find_by_class("card");
        self.move_all(ui, 0);
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        self.move_all(ui, k);
    }
}
