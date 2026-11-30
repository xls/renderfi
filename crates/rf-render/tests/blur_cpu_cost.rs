//! What a blur costs on the CPU (`effect_cpu::blur`, the definition the CPU
//! renderer draws with). Run it by hand:
//!
//! ```sh
//! cargo test --release -p rf-render --test blur_cpu_cost -- --ignored --nocapture
//! ```

use rf_render::effect_cpu::{Edge, Pixels, blur};
use rf_util::time::Instant;

#[test]
#[ignore]
fn blur_cpu_cost() {
    let (w, h) = (700u32, 400u32);
    let mut p = Pixels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = ((x / 7 + y / 5) % 3) * 100 + (x * 3 + y) % 50;
            p.data[(y * w + x) as usize] = 0xFF00_0000 | v << 16 | (v / 2) << 8 | (255 - v);
        }
    }
    println!("sigma | transparent ms | clamp ms ({w} x {h})");
    for sigma in [1.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0] {
        let time = |edge| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let start = Instant::now();
                std::hint::black_box(blur(&p, sigma, edge));
                best = best.min(start.elapsed().as_secs_f64() * 1e3);
            }
            best
        };
        println!("{sigma:>5} | {:>14.2} | {:>8.2}", time(Edge::Transparent), time(Edge::Clamp));
    }
}
