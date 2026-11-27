//! Reading samples between samples, for playback at another speed.
//!
//! Positions are fixed point: 32 bits of whole frames and 32 bits of
//! fraction in a `u64` ([`FRAC_ONE`] is one frame). Fixed point adds the
//! same way on every machine, so playback is the same everywhere.
//!
//! Three qualities:
//! - [`Interp::Linear`]: two samples. Cheap; dull and with some aliasing.
//! - [`Interp::Cubic`]: four samples (Catmull-Rom). A good default for
//!   varispeed.
//! - [`Interp::Sinc`]: sixteen samples, a Kaiser-windowed sinc filter from
//!   a table of 512 phases. Best quality; about four times the cost of
//!   cubic. Its cutoff is fixed at 0.95 of the source's Nyquist frequency,
//!   so playing much faster than the source rate still aliases (a later
//!   step: a cutoff that follows the speed).

use std::sync::OnceLock;

/// One frame in fixed point.
pub const FRAC_ONE: u64 = 1 << 32;

/// The samples of padding before and after each channel of a clip, so the
/// interpolators can read around the ends without checks.
pub const PAD: usize = 16;

/// Sinc filter length and table size.
pub const SINC_TAPS: usize = 16;
const SINC_PHASES: usize = 512;
/// Taps before the sample at the position (the rest come after it).
const SINC_BEFORE: usize = SINC_TAPS / 2 - 1;

/// Interpolation quality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interp {
    Linear,
    #[default]
    Cubic,
    Sinc,
}

impl Interp {
    /// How many samples before the position it reads.
    pub fn before(self) -> usize {
        match self {
            Interp::Linear => 0,
            Interp::Cubic => 1,
            Interp::Sinc => SINC_BEFORE,
        }
    }

    /// How many samples it reads in all.
    pub fn taps(self) -> usize {
        match self {
            Interp::Linear => 2,
            Interp::Cubic => 4,
            Interp::Sinc => SINC_TAPS,
        }
    }

    /// The value at `frac` (0 to 1) after `w[self.before()]`. `w` holds at
    /// least `self.taps()` samples starting `before()` samples earlier.
    #[inline]
    pub fn read(self, w: &[f32], frac: u32) -> f32 {
        let f = frac as f32 * (1.0 / FRAC_ONE as f32);
        match self {
            Interp::Linear => w[0] + (w[1] - w[0]) * f,
            Interp::Cubic => {
                let (xm1, x0, x1, x2) = (w[0], w[1], w[2], w[3]);
                let c1 = 0.5 * (x1 - xm1);
                let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
                let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
                ((c3 * f + c2) * f + c1) * f + x0
            }
            Interp::Sinc => {
                let t = sinc_table();
                // phase and the fraction between two phases
                let p = (frac >> (32 - 9)) as usize; // 9 bits: 512 phases
                let pf = (frac & ((1 << 23) - 1)) as f32 * (1.0 / (1u32 << 23) as f32);
                let k0 = &t[p * SINC_TAPS..p * SINC_TAPS + SINC_TAPS];
                let k1 = &t[(p + 1) * SINC_TAPS..(p + 1) * SINC_TAPS + SINC_TAPS];
                let mut a = 0.0f32;
                let mut b = 0.0f32;
                for i in 0..SINC_TAPS {
                    a += w[i] * k0[i];
                    b += w[i] * k1[i];
                }
                a + (b - a) * pf
            }
        }
    }
}

/// The sinc table: `SINC_PHASES + 1` rows of `SINC_TAPS` weights. Made on
/// first use; [`warm_up`] makes it before the audio thread needs it.
pub fn sinc_table() -> &'static [f32] {
    static TABLE: OnceLock<Box<[f32]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let beta = 9.0f64;
        let cut = 0.95f64;
        let half = SINC_TAPS as f64 / 2.0;
        let i0b = bessel_i0(beta);
        let mut t = vec![0.0f32; (SINC_PHASES + 1) * SINC_TAPS];
        for p in 0..=SINC_PHASES {
            let frac = p as f64 / SINC_PHASES as f64;
            let row = &mut t[p * SINC_TAPS..(p + 1) * SINC_TAPS];
            let mut sum = 0.0f64;
            let mut w = [0.0f64; SINC_TAPS];
            for (k, wk) in w.iter_mut().enumerate() {
                let x = k as f64 - SINC_BEFORE as f64 - frac;
                let s = if x == 0.0 { cut } else { (std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * x) };
                let r = x / half;
                let win = if r.abs() >= 1.0 { 0.0 } else { bessel_i0(beta * (1.0 - r * r).sqrt()) / i0b };
                *wk = s * win;
                sum += *wk;
            }
            for (o, wk) in row.iter_mut().zip(w) {
                *o = (wk / sum) as f32;
            }
        }
        t.into_boxed_slice()
    })
}

/// Makes the tables now (on the app's thread), so the audio thread never
/// builds them.
pub fn warm_up() {
    sinc_table();
    super::tone::sine_table();
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..50 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < 1e-12 * sum {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_on_samples() {
        let w: Vec<f32> = (0..SINC_TAPS).map(|i| (i as f32 * 0.7).sin()).collect();
        for q in [Interp::Linear, Interp::Cubic, Interp::Sinc] {
            let at = q.before();
            let got = q.read(&w[..q.taps()], 0);
            // the sinc filter cuts a little below Nyquist, so it is not exact
            assert!((got - w[at]).abs() < 1e-4, "{q:?}: {got} vs {}", w[at]);
        }
        // halfway on a line is the middle for every quality
        let line: Vec<f32> = (0..SINC_TAPS).map(|i| i as f32).collect();
        for q in [Interp::Linear, Interp::Cubic, Interp::Sinc] {
            let got = q.read(&line[..q.taps()], 1 << 31);
            assert!((got - (q.before() as f32 + 0.5)).abs() < 2e-3, "{q:?}: {got}");
        }
    }

    /// A sine read at a fractional speed: sinc beats cubic beats linear.
    #[test]
    fn quality_order() {
        let n = 400;
        let freq = 0.11; // cycles per sample
        let src: Vec<f32> = (0..n).map(|i| (2.0 * std::f64::consts::PI * freq * i as f64).sin() as f32).collect();
        let mut errs = Vec::new();
        for q in [Interp::Linear, Interp::Cubic, Interp::Sinc] {
            let mut worst = 0.0f64;
            let mut pos: u64 = 50 * FRAC_ONE;
            while pos < 300 * FRAC_ONE {
                let i = (pos >> 32) as usize;
                let w = &src[i - q.before()..i - q.before() + q.taps()];
                let got = q.read(w, pos as u32) as f64;
                let want = (2.0 * std::f64::consts::PI * freq * (pos as f64 / FRAC_ONE as f64)).sin();
                worst = worst.max((got - want).abs());
                pos += (FRAC_ONE as f64 * 0.731) as u64;
            }
            errs.push(worst);
        }
        assert!(errs[0] > errs[1] && errs[1] > errs[2], "{errs:?}");
        assert!(errs[2] < 2e-3, "{errs:?}");
    }
}
