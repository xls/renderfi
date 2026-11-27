//! Meters: peak, RMS and loudness (LUFS-lite).
//!
//! The audio thread measures each block and writes the results into
//! atomics ([`MeterSlot`]); the app reads them at display rate. Nothing
//! locks: a peak is "the largest since the app last read" (an atomic
//! maximum the reader resets), RMS and loudness are the latest values.
//!
//! Loudness follows ITU-R BS.1770 with a few simplifications ("lite"):
//! K-weighting (two biquad filters), momentary (400 ms), short-term (3 s)
//! and integrated loudness with the absolute (-70 LUFS) and relative
//! (-10 LU) gates, measured in 100 ms steps, for two channels with equal
//! weights. Integrated loudness uses a histogram of 0.1 LU steps, so it
//! is exact to about 0.05 LU.

use std::sync::atomic::{AtomicU32, Ordering};

/// What the audio thread publishes for one node. On its own cache line.
#[repr(align(64))]
#[derive(Debug, Default)]
pub struct MeterSlot {
    peak: [AtomicU32; 2],
    rms: [AtomicU32; 2],
    clips: AtomicU32,
    momentary: AtomicU32,
    short_term: AtomicU32,
    integrated: AtomicU32,
}

/// One reading of a node's meter (linear values, 1.0 = full scale).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterReading {
    /// The largest sample of each side since the last reading.
    pub peak: [f32; 2],
    /// The RMS of each side over about the last 300 ms.
    pub rms: [f32; 2],
    /// Blocks that went over full scale since the last reading.
    pub clips: u32,
}

/// Loudness of a node that measures it (the master), in LUFS.
/// `f32::NEG_INFINITY` while silent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    pub momentary: f32,
    pub short_term: f32,
    pub integrated: f32,
}

impl MeterSlot {
    /// Reads and resets the peaks and the clip count (the app's side).
    pub fn take(&self) -> MeterReading {
        let f = |a: &AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        let g = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        MeterReading { peak: [f(&self.peak[0]), f(&self.peak[1])], rms: [g(&self.rms[0]), g(&self.rms[1])], clips: self.clips.swap(0, Ordering::Relaxed) }
    }

    /// The latest loudness (the app's side).
    pub fn loudness(&self) -> Loudness {
        let g = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        Loudness { momentary: g(&self.momentary), short_term: g(&self.short_term), integrated: g(&self.integrated) }
    }

    /// Publishes a block (the audio thread's side). Peaks of positive
    /// floats order like their bits, so an integer maximum works.
    #[inline]
    pub fn publish(&self, peak: [f32; 2], rms: [f32; 2]) {
        for c in 0..2 {
            self.peak[c].fetch_max(peak[c].to_bits(), Ordering::Relaxed);
            self.rms[c].store(rms[c].to_bits(), Ordering::Relaxed);
        }
        if peak[0] > 1.0 || peak[1] > 1.0 {
            self.clips.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn publish_loudness(&self, l: Loudness) {
        self.momentary.store(l.momentary.to_bits(), Ordering::Relaxed);
        self.short_term.store(l.short_term.to_bits(), Ordering::Relaxed);
        self.integrated.store(l.integrated.to_bits(), Ordering::Relaxed);
    }

    /// Clears everything (a fresh slot for a new node).
    pub fn clear(&self) {
        self.take();
        for a in [&self.rms[0], &self.rms[1]] {
            a.store(0, Ordering::Relaxed);
        }
        let silent = Loudness { momentary: f32::NEG_INFINITY, short_term: f32::NEG_INFINITY, integrated: f32::NEG_INFINITY };
        self.publish_loudness(silent);
    }
}

/// The RMS state of one node on the audio thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RmsState {
    mean_sq: [f32; 2],
}

impl RmsState {
    /// Adds a block: `sum_sq` of each side over `n` frames; `alpha` is the
    /// smoothing for a block of this size (see [`rms_alpha`]). Returns the
    /// RMS now.
    #[inline]
    pub fn update(&mut self, sum_sq: [f32; 2], n: usize, alpha: f32) -> [f32; 2] {
        let inv = 1.0 / n.max(1) as f32;
        let mut out = [0.0; 2];
        for c in 0..2 {
            let ms = sum_sq[c] * inv;
            self.mean_sq[c] += (ms - self.mean_sq[c]) * alpha;
            // flush tiny values to zero so silence reads as zero
            if self.mean_sq[c] < 1e-20 {
                self.mean_sq[c] = 0.0;
            }
            out[c] = self.mean_sq[c].sqrt();
        }
        out
    }
}

/// The smoothing of [`RmsState::update`] for blocks of `n` frames: a time
/// constant of 300 ms.
pub fn rms_alpha(n: usize, sample_rate: u32) -> f32 {
    1.0 - (-(n as f64) / (0.3 * sample_rate as f64)).exp() as f32
}

/// A biquad filter in direct form I with its own state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The two K-weighting filters of BS.1770 for a sample rate.
fn k_weighting(rate: f64) -> [Biquad; 2] {
    use std::f64::consts::PI;
    // stage 1: a high shelf, +4 dB above about 1.7 kHz (the head)
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Default::default()
    };
    // stage 2: a high pass at about 38 Hz
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], ..Default::default() };
    [shelf, hp]
}

const HIST_BINS: usize = 800; // 0.1 LU steps from -70 to +10 LUFS
const HIST_LOW: f64 = -70.0;

/// Loudness measurement of one stereo node on the audio thread. About
/// 10 KB of plain data (the histogram), copied when a graph is swapped.
#[derive(Clone, Debug, PartialEq)]
pub struct LoudnessState {
    filters: [[Biquad; 2]; 2],
    /// Samples per 100 ms step.
    step: u32,
    /// Samples and weighted energy in the current step.
    in_step: u32,
    energy: f64,
    /// Energy of the last 30 steps (3 s), a ring.
    steps: [f64; 30],
    filled: u32,
    pos: u32,
    hist_count: [u32; HIST_BINS],
    hist_energy: [f64; HIST_BINS],
}

impl LoudnessState {
    pub fn new(sample_rate: u32) -> LoudnessState {
        let k = k_weighting(sample_rate as f64);
        LoudnessState {
            filters: [k, k],
            step: (sample_rate / 10).max(1),
            in_step: 0,
            energy: 0.0,
            steps: [0.0; 30],
            filled: 0,
            pos: 0,
            hist_count: [0; HIST_BINS],
            hist_energy: [0.0; HIST_BINS],
        }
    }

    /// Measures a block of the two sides; publishes into `slot` at each
    /// 100 ms step.
    pub fn update(&mut self, l: &[f32], r: &[f32], slot: &MeterSlot) {
        for (&a, &b) in l.iter().zip(r) {
            let [f0, f1] = &mut self.filters[0];
            let x = f1.run(f0.run(a as f64));
            let [g0, g1] = &mut self.filters[1];
            let y = g1.run(g0.run(b as f64));
            self.energy += x * x + y * y;
            self.in_step += 1;
            if self.in_step == self.step {
                self.end_step(slot);
            }
        }
    }

    fn end_step(&mut self, slot: &MeterSlot) {
        self.steps[self.pos as usize] = self.energy / self.step as f64;
        self.pos = (self.pos + 1) % 30;
        self.filled = (self.filled + 1).min(30);
        self.energy = 0.0;
        self.in_step = 0;
        let mean = |k: usize| -> f64 {
            let k = k.min(self.filled as usize).max(1);
            (0..k).map(|i| self.steps[(self.pos as usize + 30 - 1 - i) % 30]).sum::<f64>() / k as f64
        };
        let momentary = mean(4);
        let short = mean(30);
        // gating blocks: 400 ms, every 100 ms (75% overlap)
        if self.filled >= 4 {
            let lufs = to_lufs(momentary);
            if lufs > HIST_LOW {
                let bin = (((lufs - HIST_LOW) * 10.0) as usize).min(HIST_BINS - 1);
                self.hist_count[bin] += 1;
                self.hist_energy[bin] += momentary;
            }
        }
        let integrated = self.integrated();
        let m = if self.filled >= 4 { to_lufs(momentary) } else { f64::NEG_INFINITY };
        let s = if self.filled >= 30 { to_lufs(short) } else { f64::NEG_INFINITY };
        slot.publish_loudness(Loudness { momentary: m as f32, short_term: s as f32, integrated: integrated as f32 });
    }

    /// Integrated loudness with the two gates.
    fn integrated(&self) -> f64 {
        let (mut n, mut e) = (0u64, 0.0f64);
        for i in 0..HIST_BINS {
            n += self.hist_count[i] as u64;
            e += self.hist_energy[i];
        }
        if n == 0 {
            return f64::NEG_INFINITY;
        }
        let gate = to_lufs(e / n as f64) - 10.0;
        let first = (((gate - HIST_LOW) * 10.0).ceil().max(0.0) as usize).min(HIST_BINS);
        let (mut n2, mut e2) = (0u64, 0.0f64);
        for i in first..HIST_BINS {
            n2 += self.hist_count[i] as u64;
            e2 += self.hist_energy[i];
        }
        if n2 == 0 { f64::NEG_INFINITY } else { to_lufs(e2 / n2 as f64) }
    }
}

fn to_lufs(mean_sq: f64) -> f64 {
    if mean_sq <= 0.0 { f64::NEG_INFINITY } else { -0.691 + 10.0 * mean_sq.log10() }
}

/// Linear gain to dB (-inf for 0).
pub fn to_db(gain: f32) -> f32 {
    if gain <= 0.0 { f32::NEG_INFINITY } else { 20.0 * gain.log10() }
}

/// dB to linear gain (0 for -inf).
pub fn from_db(db: f32) -> f32 {
    if db == f32::NEG_INFINITY { 0.0 } else { 10f32.powf(db / 20.0) }
}

/// How a meter moves on screen: up at once, down at a fixed speed, with a
/// peak mark that holds a while. For the app's side (not real-time code).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ballistics {
    /// The bar, in dB.
    pub level_db: f32,
    /// The peak mark, in dB.
    pub hold_db: f32,
    hold_left: f32,
    /// How fast the bar falls, dB per second.
    pub fall_db_per_s: f32,
    /// How long the peak mark stays, seconds.
    pub hold_s: f32,
    /// The floor of the scale, dB.
    pub floor_db: f32,
}

impl Default for Ballistics {
    fn default() -> Ballistics {
        Ballistics { level_db: -90.0, hold_db: -90.0, hold_left: 0.0, fall_db_per_s: 26.0, hold_s: 1.5, floor_db: -90.0 }
    }
}

impl Ballistics {
    /// A new peak (linear) after `dt` seconds.
    pub fn update(&mut self, peak: f32, dt: f32) {
        let db = to_db(peak).max(self.floor_db);
        self.level_db = (self.level_db - self.fall_db_per_s * dt).max(db).max(self.floor_db);
        self.hold_left -= dt;
        if db >= self.hold_db || self.hold_left <= 0.0 {
            if db >= self.hold_db {
                self.hold_left = self.hold_s;
            }
            self.hold_db = if db >= self.hold_db { db } else { (self.hold_db - self.fall_db_per_s * 2.0 * dt).max(self.level_db) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_reset_on_read() {
        let s = MeterSlot::default();
        s.publish([0.5, 0.25], [0.1, 0.1]);
        s.publish([0.3, 0.75], [0.2, 0.2]);
        let r = s.take();
        assert_eq!(r.peak, [0.5, 0.75]);
        assert_eq!(r.rms, [0.2, 0.2]);
        assert_eq!(r.clips, 0);
        s.publish([1.5, 0.0], [0.0, 0.0]);
        assert_eq!(s.take().clips, 1);
        assert_eq!(s.take().peak, [0.0, 0.0]);
    }

    #[test]
    fn rms_of_a_sine() {
        let mut st = RmsState::default();
        let rate = 48_000;
        let n = 128;
        let mut rms = [0.0; 2];
        let mut phase = 0.0f64;
        for _ in 0..2000 {
            let mut ss = 0.0f32;
            for _ in 0..n {
                let x = phase.sin() as f32;
                phase += 2.0 * std::f64::consts::PI * 1000.0 / rate as f64;
                ss += x * x;
            }
            rms = st.update([ss, ss], n, rms_alpha(n, rate));
        }
        assert!((rms[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01, "{rms:?}");
    }

    /// A 1 kHz sine at -20 dBFS on both channels reads about -20 LUFS
    /// (BS.1770: a full-scale 1 kHz sine on one channel is -3.01 LUFS).
    #[test]
    fn loudness_of_a_sine() {
        let rate = 48_000;
        let mut st = LoudnessState::new(rate);
        let slot = MeterSlot::default();
        slot.clear();
        let amp = from_db(-20.0);
        let mut l = vec![0.0f32; 480];
        let mut phase = 0.0f64;
        for _ in 0..500 {
            for x in l.iter_mut() {
                *x = amp * phase.sin() as f32;
                phase += 2.0 * std::f64::consts::PI * 997.0 / rate as f64;
            }
            st.update(&l, &l, &slot);
        }
        let lo = slot.loudness();
        // one channel: -3.01 + (-20) ; two equal channels add 3.01
        for v in [lo.momentary, lo.short_term, lo.integrated] {
            assert!((v - -20.0).abs() < 0.15, "{lo:?}");
        }
    }

    #[test]
    fn silence_is_minus_infinity() {
        let mut st = LoudnessState::new(48_000);
        let slot = MeterSlot::default();
        slot.clear();
        let z = vec![0.0f32; 48_000];
        st.update(&z, &z, &slot);
        assert_eq!(slot.loudness().integrated, f32::NEG_INFINITY);
    }

    #[test]
    fn ballistics_rise_fast_fall_slow() {
        let mut b = Ballistics::default();
        b.update(1.0, 0.016);
        assert_eq!(b.level_db, 0.0);
        b.update(0.0, 1.0);
        assert!((b.level_db - -26.0).abs() < 1e-3);
        assert_eq!(b.hold_db, 0.0);
        b.update(0.0, 1.0);
        assert!(b.hold_db < 0.0);
        assert!((from_db(to_db(0.5)) - 0.5).abs() < 1e-6);
    }
}
