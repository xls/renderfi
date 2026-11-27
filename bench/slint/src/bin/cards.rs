include!(concat!(env!("OUT_DIR"), "/cards.rs"));

use std::rc::Rc;

use slint::{Color, Model, ModelRc, VecModel};

const COUNT: usize = 500;
const W: f32 = 1280.0;
const H: f32 = 800.0;

fn place(i: usize, k: usize) -> (f32, f32) {
    let t = k as f32 / 60.0;
    let fi = i as f32;
    let hx = (W - 120.0) / 2.0;
    let hy = (H - 64.0) / 2.0;
    let x = hx + hx * (t * (0.5 + (i % 7) as f32 * 0.1) + fi).sin();
    let y = hy + hy * (t * (0.4 + (i % 5) as f32 * 0.1) + fi * 1.3).cos();
    (x, y)
}

/// hsl(h, s, l) to RGB, h in degrees, s and l in 0..1.
fn hsl(h: f32, s: f32, l: f32) -> Color {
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
    let to = |v: f32| ((v + m) * 255.0).round() as u8;
    Color::from_rgb_u8(to(r), to(g), to(b))
}

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    let cards = Rc::new(VecModel::from(
        (0..COUNT)
            .map(|i| {
                let (x, y) = place(i, 0);
                Card { x, y, color: hsl(((i * 37) % 360) as f32, 0.55, 0.45), label: format!("Card {i}").into() }
            })
            .collect::<Vec<_>>(),
    ));
    app.set_cards(ModelRc::from(cards.clone()));
    // Frame k moves every card to its place for frame k.
    bench_slint::run(&app, 600, move |k| {
        for i in 0..COUNT {
            let mut c = cards.row_data(i).unwrap();
            (c.x, c.y) = place(i, k);
            cards.set_row_data(i, c);
        }
    });
}
