//! Blurred rounded-rectangle shadows (CSS `box-shadow`), computed in closed form.
//!
//! The same formula runs in the GPU shader (`shaders/ui.frag`, KIND_SHADOW),
//! so the CPU and GPU draw the same shadow. It is Evan Wallace's method: the
//! blur is exact across one axis (an `erf`) and sampled at 4 points along the
//! other, which is very close to a true Gaussian blur of a rounded box.

/// CSS blur radius -> Gaussian sigma (CSS: the blur radius is 2 sigma).
pub fn sigma(blur: f32) -> f32 {
    (blur * 0.5).max(0.0)
}

/// How far the shadow reaches outside its box.
pub fn reach(sigma: f32) -> f32 {
    3.0 * sigma + 1.0
}

pub(crate) fn erf(x: f32) -> f32 {
    // Abramowitz & Stegun 7.1.27 (max error ~5e-4), the same as the shader
    let (s, a) = (x.signum(), x.abs());
    let mut t = 1.0 + (0.278_393 + (0.230_389 + 0.078_108 * (a * a)) * a) * a;
    t *= t;
    s - s / (t * t)
}

pub(crate) fn gaussian(x: f32, sigma: f32) -> f32 {
    (-(x * x) / (2.0 * sigma * sigma)).exp() / (2.506_628_3 * sigma)
}

/// Coverage of one row of the blurred box at height `y` (relative to the center).
fn row(x: f32, y: f32, sigma: f32, corner: f32, half: (f32, f32)) -> f32 {
    let delta = (half.1 - corner - y.abs()).min(0.0);
    let curved = half.0 - corner + (corner * corner - delta * delta).max(0.0).sqrt();
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    let a = 0.5 + 0.5 * erf((x - curved) * k);
    let b = 0.5 + 0.5 * erf((x + curved) * k);
    b - a
}

/// Shadow alpha (0..1) at pixel center (px, py) for the box x0, y0, x1, y1.
pub fn alpha(px: f32, py: f32, rect: [f32; 4], radius: f32, sigma: f32) -> f32 {
    let half = ((rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5);
    if half.0 <= 0.0 || half.1 <= 0.0 {
        return 0.0;
    }
    let corner = radius.min(half.0).min(half.1).max(0.0);
    let (x, y) = (px - (rect[0] + rect[2]) * 0.5, py - (rect[1] + rect[3]) * 0.5);
    if sigma < 0.01 {
        // no blur: the plain box (pixel-center sampling is enough for shadows)
        let inside = x.abs() <= half.0 && y.abs() <= half.1;
        let q = (x.abs() - half.0 + corner, y.abs() - half.1 + corner);
        let in_corner = q.0 > 0.0 && q.1 > 0.0 && q.0.hypot(q.1) > corner;
        return if inside && !in_corner { 1.0 } else { 0.0 };
    }
    let (low, high) = (y - half.1, y + half.1);
    // (max then min, not clamp: a box with a size that is not finite has NaN bounds)
    let start = (-3.0 * sigma).max(low).min(high);
    let end = (3.0 * sigma).max(low).min(high);
    let step = (end - start) / 4.0;
    let mut t = start + step * 0.5;
    let mut value = 0.0;
    for _ in 0..4 {
        value += row(x, y - t, sigma, corner, half) * gaussian(t, sigma) * step;
        t += step;
    }
    value.clamp(0.0, 1.0)
}

/// The alpha of every pixel of a shadow's picture: `w x h` pixels, the box
/// `reach` pixels inside each edge (what the CPU renderer draws as an
/// image). The same numbers, to the bit, as [`alpha`] at each pixel's
/// center, with less work:
///
/// - The rows between the round corners and the blur of the top and
///   bottom edges are all the same row: one is worked out and copied.
/// - In a row, the pixels far from the left and right edges all have one
///   value: there the two `erf` of each of the four samples are exactly
///   -1 and 1.
///
/// So the work is about the border of the picture, not its area: a card of
/// 1100 x 900 pixels with a blur of 24 takes 2.9 ms and not 30 ms.
pub fn alphas(w: u32, h: u32, reach: f32, radius: f32, sigma: f32) -> Vec<f32> {
    let (w, h) = (w as usize, h as usize);
    let rect = [reach, reach, w as f32 - reach, h as f32 - reach];
    let mut out = vec![0.0f32; w * h];
    let at = |x: usize, y: usize| alpha(x as f32 + 0.5, y as f32 + 0.5, rect, radius, sigma);
    let half = ((rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5);
    // (as in `alpha`; the box must have a size and the blur must be one)
    let plain = !(half.0 > 0.0 && half.1 > 0.0 && sigma >= 0.01 && sigma.is_finite() && radius.is_finite());
    if plain {
        for y in 0..h {
            for x in 0..w {
                out[y * w + x] = at(x, y);
            }
        }
        return out;
    }
    let corner = radius.min(half.0).min(half.1).max(0.0);
    let center = ((rect[0] + rect[2]) * 0.5, (rect[1] + rect[3]) * 0.5);
    // A row whose four samples all see the straight part of the left and
    // right edges, with all of the blur inside the box from top to bottom
    // (half a pixel of room for the rounding of the numbers).
    let same_row = |y: usize| {
        let d = y as f32 + 0.5 - center.1;
        d - half.1 <= -3.0 * sigma && d + half.1 >= 3.0 * sigma && half.1 - corner - (d.abs() + 3.0 * sigma) >= 0.5
    };
    // A pixel this far inside the straight part of both edges: the
    // arguments of `erf` are 6 and more, where it is exactly 1.
    let flat = |x: usize| half.0 - corner - (x as f32 + 0.5 - center.0).abs() >= 8.6 * sigma + 0.5;
    let (first_flat, last_flat) = ((0..w).find(|&x| flat(x)), (0..w).rev().find(|&x| flat(x)));
    let mut copied: Option<usize> = None;
    for y in 0..h {
        let row = y * w;
        if same_row(y) {
            if let Some(from) = copied {
                out.copy_within(from * w..from * w + w, row);
                continue;
            }
            copied = Some(y);
        }
        match (first_flat, last_flat) {
            (Some(a), Some(b)) if b > a => {
                for x in (0..=a).chain(b..w) {
                    out[row + x] = at(x, y);
                }
                let value = out[row + a];
                out[row + a + 1..row + b].fill(value);
            }
            _ => {
                for x in 0..w {
                    out[row + x] = at(x, y);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `alphas` is `alpha` at every pixel, to the bit: for large and small
    /// boxes, round and square, with small and large blurs.
    #[test]
    fn the_picture_of_a_shadow_is_the_formula_at_each_pixel() {
        assert_eq!((erf(6.0), erf(-6.0)), (1.0, -1.0), "what the flat part of a row counts on");
        let mut shortcuts = 0;
        for (w, h, blur, radius) in [(300u32, 200u32, 8.0f32, 12.0f32), (640, 480, 24.0, 40.0), (257, 91, 3.0, 0.0), (120, 400, 16.0, 500.0), (60, 60, 30.0, 4.0), (500, 30, 2.0, 15.0), (33, 17, 0.0, 3.0), (801, 603, 1.5, 7.25)] {
            let s = sigma(blur);
            let reach = reach(s).ceil();
            let fast = alphas(w, h, reach, radius, s);
            let rect = [reach, reach, w as f32 - reach, h as f32 - reach];
            let mut same_rows = 0;
            for y in 0..h {
                for x in 0..w {
                    let want = alpha(x as f32 + 0.5, y as f32 + 0.5, rect, radius, s);
                    let got = fast[(y * w + x) as usize];
                    assert_eq!(got.to_bits(), want.to_bits(), "{w}x{h} blur {blur} radius {radius}: pixel {x}, {y}: {got} against {want}");
                }
                same_rows += (y > 0 && fast[(y * w) as usize..((y + 1) * w) as usize] == fast[((y - 1) * w) as usize..(y * w) as usize]) as u32;
            }
            shortcuts += (same_rows > h / 3) as u32;
        }
        assert!(shortcuts >= 4, "the large boxes have rows that are the same");
    }

    /// `cargo test --release -p rf-render --lib shadow_picture_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn shadow_picture_cost() {
        for (name, w, h, blur, radius) in [("a card, 1100 x 900, blur 24", 1174u32, 974u32, 24.0f32, 42.0f32), ("a book cover, 240 x 340, blur 18", 296, 396, 18.0, 6.0), ("a button, 200 x 60, blur 8", 226, 86, 8.0, 10.0), ("a small box with a wide blur, 80 x 80, blur 60", 262, 262, 60.0, 8.0)] {
            let s = sigma(blur);
            let reach = reach(s).ceil();
            let rect = [reach, reach, w as f32 - reach, h as f32 - reach];
            let time = |f: &dyn Fn() -> f32| {
                let mut best = f64::MAX;
                for _ in 0..7 {
                    let t0 = rf_util::time::Instant::now();
                    std::hint::black_box(f());
                    best = best.min(t0.elapsed().as_secs_f64() * 1e3);
                }
                best
            };
            let each = time(&|| (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| alpha(x as f32 + 0.5, y as f32 + 0.5, rect, radius, s)).sum());
            let fast = time(&|| alphas(w, h, reach, radius, s).iter().sum());
            println!("{name}: each pixel {each:.2} ms, now {fast:.2} ms ({:.1} times)", each / fast);
        }
    }

    #[test]
    fn shadow_shape() {
        let r = [10.0, 10.0, 110.0, 60.0];
        let s = sigma(8.0);
        // deep inside: fully dark; at the edge: about half; far away: nothing
        assert!(alpha(60.0, 35.0, r, 4.0, s) > 0.98);
        let edge = alpha(10.0, 35.0, r, 4.0, s);
        assert!((edge - 0.5).abs() < 0.05, "{edge}");
        assert!(alpha(10.0 - reach(s), 35.0, r, 4.0, s) < 0.01);
        // corners are softer than edges
        assert!(alpha(10.0, 10.0, r, 4.0, s) < edge);
        // no blur = hard box
        assert_eq!(alpha(50.0, 30.0, r, 0.0, 0.0), 1.0);
        assert_eq!(alpha(5.0, 30.0, r, 0.0, 0.0), 0.0);
    }
}
