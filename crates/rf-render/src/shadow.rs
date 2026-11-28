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

#[cfg(test)]
mod tests {
    use super::*;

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
