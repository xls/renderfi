//! A test-tone generator: sine, saw, square, triangle and white noise.
//!
//! The phase is a `u32` that wraps by itself (2^32 is one cycle), so the
//! tone is the same on every machine and never drifts. The sine comes from
//! a table of 4096 points with linear interpolation (error under -130 dB).
//! Saw and square use PolyBLEP to round their edges, so they alias much
//! less than plain ones.

use std::sync::OnceLock;

/// The shape of a test tone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wave {
    #[default]
    Sine,
    Saw,
    Square,
    Triangle,
    /// White noise from a fixed seed.
    Noise,
}

const TABLE_BITS: u32 = 12;
const TABLE: usize = 1 << TABLE_BITS;

/// The sine table (one cycle, plus one point to read past the end).
pub fn sine_table() -> &'static [f32] {
    static T: OnceLock<Box<[f32]>> = OnceLock::new();
    T.get_or_init(|| (0..=TABLE).map(|i| (2.0 * std::f64::consts::PI * i as f64 / TABLE as f64).sin() as f32).collect())
}

/// One oscillator: the phase and the noise state. Plain data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Osc {
    pub phase: u32,
    noise: u32,
}

impl Default for Osc {
    fn default() -> Osc {
        Osc { phase: 0, noise: 0x1234_5678 }
    }
}

/// The phase step for `freq` Hz at `rate` Hz.
#[inline]
pub fn phase_inc(freq: f32, rate: u32) -> u32 {
    let f = (freq as f64 / rate.max(1) as f64).clamp(0.0, 0.5);
    (f * 4_294_967_296.0) as u32
}

#[inline]
fn blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

impl Osc {
    /// One sample at the current phase, then a step of `inc`.
    #[inline]
    pub fn next(&mut self, wave: Wave, inc: u32) -> f32 {
        let p = self.phase;
        self.phase = p.wrapping_add(inc);
        let t = p as f32 * (1.0 / 4_294_967_296.0);
        let dt = inc as f32 * (1.0 / 4_294_967_296.0);
        match wave {
            Wave::Sine => {
                let tab = sine_table();
                let i = (p >> (32 - TABLE_BITS)) as usize;
                let f = (p << TABLE_BITS) as f32 * (1.0 / 4_294_967_296.0);
                tab[i] + (tab[i + 1] - tab[i]) * f
            }
            Wave::Saw => 2.0 * t - 1.0 - blep(t, dt),
            Wave::Square => {
                let t2 = (t + 0.5).fract();
                let v = if t < 0.5 { 1.0 } else { -1.0 };
                v + blep(t, dt) - blep(t2, dt)
            }
            Wave::Triangle => {
                if t < 0.5 {
                    4.0 * t - 1.0
                } else {
                    3.0 - 4.0 * t
                }
            }
            Wave::Noise => {
                let mut x = self.noise;
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                self.noise = x;
                (x as i32) as f32 * (1.0 / 2_147_483_648.0)
            }
        }
    }

    /// Fills `out` with a tone of a fixed step, times `level`.
    pub fn fill(&mut self, wave: Wave, inc: u32, level: f32, out: &mut [f32]) {
        for o in out.iter_mut() {
            *o = self.next(wave, inc) * level;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_matches_std() {
        let mut o = Osc::default();
        let inc = phase_inc(997.0, 48_000);
        let mut worst = 0.0f64;
        for i in 0..10_000u64 {
            let got = o.next(Wave::Sine, inc) as f64;
            let phase = (i * inc as u64) as u32 as f64 / 4_294_967_296.0;
            worst = worst.max((got - (2.0 * std::f64::consts::PI * phase).sin()).abs());
        }
        assert!(worst < 1e-6, "{worst}");
    }

    #[test]
    fn shapes_stay_in_range() {
        for w in [Wave::Saw, Wave::Square, Wave::Triangle, Wave::Noise] {
            let mut o = Osc::default();
            let inc = phase_inc(440.0, 48_000);
            let mut out = [0.0f32; 4800];
            o.fill(w, inc, 1.0, &mut out);
            assert!(out.iter().all(|x| x.abs() <= 1.05), "{w:?}");
            let mean = out.iter().sum::<f32>() / out.len() as f32;
            assert!(mean.abs() < 0.05, "{w:?} mean {mean}");
        }
    }
}
