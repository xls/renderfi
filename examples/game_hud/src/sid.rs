//! A small synthesizer in the manner of the SID, the sound chip of the
//! Commodore 64, written from its public behaviour (no code of any
//! emulator). The game's sounds (audio.rs) play on a few of these chips.
//!
//! One chip has three voices and one filter:
//! - each voice has a 24-bit phase accumulator, clocked at about 1 MHz,
//!   and the waveforms triangle, sawtooth, pulse (with a 12-bit pulse
//!   width) and noise (from a 23-bit shift register, clocked when bit 19
//!   of the accumulator rises); waveforms that are on together are ANDed;
//! - an ADSR envelope with the SID's rate table, its exponential decay
//!   and a gate;
//! - ring modulation (the triangle of a voice takes the top bit of the
//!   voice before it) and hard sync (the voice before it restarts it);
//! - one multimode filter: a state-variable filter with low, band and high
//!   pass, a cutoff and a resonance, and the voices routed through it;
//! - a master volume.
//!
//! The chip does not step once a clock cycle: it steps `OVERSAMPLE` times
//! an output sample and moves the accumulators and envelopes by as many
//! cycles as fit, then averages the steps and smooths the result (simple
//! band-limiting, so pulses and saws do not alias badly). `sample` never
//! allocates: it runs on the audio thread.

#![cfg_attr(not(feature = "sound"), allow(dead_code))]

/// The chip's clock in Hz (a PAL machine's).
pub const CLOCK: f64 = 985_248.0;
/// Steps of the chip per output sample.
const OVERSAMPLE: usize = 4;

/// The waveform and control bits of a voice, as in the SID's control
/// register.
pub const GATE: u8 = 0x01;
pub const SYNC: u8 = 0x02;
pub const RING: u8 = 0x04;
pub const TRI: u8 = 0x10;
pub const SAW: u8 = 0x20;
pub const PULSE: u8 = 0x40;
pub const NOISE: u8 = 0x80;

/// The filter's modes.
pub const LOW: u8 = 1;
pub const BAND: u8 = 2;
pub const HIGH: u8 = 4;

/// Clock cycles per envelope step for each attack value 0 to 15 (the
/// SID's rate table: 2 ms to 8 s from zero to full). Decay and release use
/// the same periods, made longer by the exponential steps.
pub const RATES: [u32; 16] = [9, 32, 63, 95, 149, 220, 267, 313, 392, 977, 1954, 3126, 3907, 11720, 19532, 31251];

/// The first value of the noise register after a reset.
pub const NOISE_SEED: u32 = 0x7F_FFF8;

/// One step of the 23-bit noise register: bits 22 and 17 make the new bit 0.
pub fn lfsr_step(r: u32) -> u32 {
    let bit = ((r >> 22) ^ (r >> 17)) & 1;
    ((r << 1) | bit) & 0x7F_FFFF
}

/// The 8 bits of noise the register shows: its bits 20, 18, 14, 11, 9,
/// 5, 2 and 0, from the top.
pub fn lfsr_out(r: u32) -> u32 {
    ((r >> 13) & 0x80) | ((r >> 12) & 0x40) | ((r >> 9) & 0x20) | ((r >> 7) & 0x10) | ((r >> 6) & 0x08) | ((r >> 3) & 0x04) | ((r >> 1) & 0x02) | (r & 0x01)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Attack,
    Decay,
    Release,
}

/// The envelope: an 8-bit counter that a rate counter moves.
#[derive(Clone, Copy)]
pub struct Envelope {
    stage: Stage,
    pub level: u8,
    rate: f32,
    exp: u8,
    ad: u8,
    sr: u8,
}

impl Envelope {
    fn new() -> Envelope {
        Envelope { stage: Stage::Release, level: 0, rate: 0.0, exp: 0, ad: 0, sr: 0 }
    }

    /// How many rate periods each decay or release step waits at this
    /// level: the SID's piecewise exponential curve.
    fn exp_period(level: u8) -> u8 {
        match level {
            0x5E.. => 1,
            0x37.. => 2,
            0x1B.. => 4,
            0x0F.. => 8,
            0x07.. => 16,
            _ => 30,
        }
    }

    /// `cycles` clock cycles pass.
    fn run(&mut self, cycles: f32) {
        let period = RATES[match self.stage {
            Stage::Attack => (self.ad >> 4) as usize,
            Stage::Decay => (self.ad & 15) as usize,
            Stage::Release => (self.sr & 15) as usize,
        }] as f32;
        self.rate += cycles;
        while self.rate >= period {
            self.rate -= period;
            match self.stage {
                Stage::Attack => {
                    self.level = self.level.saturating_add(1);
                    if self.level == 0xFF {
                        self.stage = Stage::Decay;
                    }
                }
                Stage::Decay | Stage::Release => {
                    let floor = if self.stage == Stage::Decay { (self.sr >> 4) * 0x11 } else { 0 };
                    if self.level > floor {
                        self.exp += 1;
                        if self.exp >= Self::exp_period(self.level) {
                            self.exp = 0;
                            self.level -= 1;
                        }
                    }
                }
            }
        }
    }
}

/// One voice.
#[derive(Clone, Copy)]
pub struct Voice {
    /// The frequency register (16 bits), the pulse width (12 bits) and the
    /// control bits.
    pub freq: u16,
    pub pw: u16,
    pub control: u8,
    /// The accumulator, 24 bits with 8 bits of fraction below them.
    acc: u32,
    lfsr: u32,
    pub env: Envelope,
    /// How loud this voice is in the mix (not a SID register: the game's
    /// mixing desk).
    pub level: f32,
    /// The accumulator's top bit rose in the last step (for sync).
    rose: bool,
}

impl Voice {
    fn new() -> Voice {
        Voice { freq: 0, pw: 0x800, control: 0, acc: 0, lfsr: NOISE_SEED, env: Envelope::new(), level: 1.0, rose: false }
    }

    /// The 12-bit waveform output; `prev` is the accumulator of the voice
    /// before it (for ring modulation).
    fn wave(&self, prev: u32) -> u32 {
        let x = self.acc >> 8;
        let mut out = 0xFFF;
        let mut any = false;
        if self.control & TRI != 0 {
            let msb = if self.control & RING != 0 { (x ^ (prev >> 8)) & 0x80_0000 } else { x & 0x80_0000 };
            let folded = if msb != 0 { !x } else { x };
            out &= (folded >> 11) & 0xFFF;
            any = true;
        }
        if self.control & SAW != 0 {
            out &= x >> 12;
            any = true;
        }
        if self.control & PULSE != 0 {
            out &= if (x >> 12) >= self.pw as u32 { 0xFFF } else { 0 };
            any = true;
        }
        if self.control & NOISE != 0 {
            out &= lfsr_out(self.lfsr) << 4;
            any = true;
        }
        if any { out } else { 0x800 }
    }
}

/// One chip: three voices, the filter, the volume, and the output's
/// smoothing.
pub struct Sid {
    pub voices: [Voice; 3],
    /// Cutoff (11 bits), resonance (4 bits), mode bits, the voices routed
    /// through the filter (bits 0 to 2), and the volume (4 bits).
    cutoff: u16,
    res: u8,
    pub mode: u8,
    pub route: u8,
    pub volume: u8,
    /// The filter's coefficients and state.
    f: f32,
    damp: f32,
    low: f32,
    band: f32,
    /// Clock cycles per step, and the steps' rate in Hz.
    cycles: f32,
    step_rate: f32,
    /// The output's one-pole smoothing and its DC blocker.
    smooth: f32,
    smooth_k: f32,
    dc_in: f32,
    dc_out: f32,
}

impl Sid {
    /// A chip for an output of `rate` samples a second.
    pub fn new(rate: u32) -> Sid {
        let step_rate = rate as f32 * OVERSAMPLE as f32;
        let smooth_k = 1.0 - (-std::f32::consts::TAU * 14_000.0f32.min(rate as f32 * 0.4) / rate as f32).exp();
        let mut sid = Sid {
            voices: [Voice::new(); 3],
            cutoff: 0x400,
            res: 0,
            mode: LOW,
            route: 0,
            volume: 15,
            f: 0.0,
            damp: 1.4,
            low: 0.0,
            band: 0.0,
            cycles: (CLOCK / step_rate as f64) as f32,
            step_rate,
            smooth: 0.0,
            smooth_k,
            dc_in: 0.0,
            dc_out: 0.0,
        };
        sid.set_filter(0x400, 0);
        sid
    }

    /// The frequency register for `hz`.
    pub fn freq_of(hz: f32) -> u16 {
        (hz as f64 * 16_777_216.0 / CLOCK).round().clamp(0.0, 65535.0) as u16
    }

    pub fn set_hz(&mut self, v: usize, hz: f32) {
        self.voices[v].freq = Sid::freq_of(hz);
    }

    /// The control bits. A gate that goes on starts the attack; one that
    /// goes off starts the release.
    pub fn set_control(&mut self, v: usize, control: u8) {
        let voice = &mut self.voices[v];
        let (was, now) = (voice.control & GATE != 0, control & GATE != 0);
        if now && !was {
            voice.env.stage = Stage::Attack;
        } else if was && !now {
            voice.env.stage = Stage::Release;
        }
        voice.control = control;
    }

    pub fn set_adsr(&mut self, v: usize, ad: u8, sr: u8) {
        (self.voices[v].env.ad, self.voices[v].env.sr) = (ad, sr);
    }

    /// The cutoff (0 to 2047) and resonance (0 to 15). The cutoff maps to
    /// about 30 Hz to 12 kHz; more resonance is less damping.
    pub fn set_filter(&mut self, cutoff: u16, res: u8) {
        (self.cutoff, self.res) = (cutoff.min(2047), res.min(15));
        let hz = 30.0 + self.cutoff as f32 / 2047.0 * 12_000.0;
        self.f = 2.0 * (std::f32::consts::PI * hz / self.step_rate).sin();
        self.damp = 1.4 - self.res as f32 / 15.0 * 1.25;
    }

    /// The next output sample, about -1 to 1.
    pub fn sample(&mut self) -> f32 {
        let mut sum = 0.0;
        for _ in 0..OVERSAMPLE {
            sum += self.step();
        }
        let x = sum / OVERSAMPLE as f32 * self.volume as f32 / 15.0;
        self.smooth += (x - self.smooth) * self.smooth_k;
        // a DC blocker, as the output stage of a real machine has
        let y = self.smooth - self.dc_in + 0.995 * self.dc_out;
        (self.dc_in, self.dc_out) = (self.smooth, y);
        y
    }

    /// One step: the accumulators, noise, sync, envelopes, waves, filter.
    fn step(&mut self) -> f32 {
        let cycles = self.cycles;
        for v in &mut self.voices {
            let old = v.acc as u64;
            let new = old + (v.freq as f64 * cycles as f64 * 256.0) as u64;
            if v.control & NOISE != 0 {
                // the noise register moves each time bit 19 rises (only
                // while noise plays: it saves work, and a silent register
                // is not heard)
                let rises = ((new + (1 << 27)) >> 28) - ((old + (1 << 27)) >> 28);
                for _ in 0..rises.min(8) {
                    v.lfsr = lfsr_step(v.lfsr);
                }
            }
            v.rose = ((new + (1 << 31)) >> 32) != ((old + (1 << 31)) >> 32);
            v.acc = new as u32;
            v.env.run(cycles);
        }
        // hard sync: the voice before restarts a voice with SYNC
        for i in 0..3 {
            let prev = (i + 2) % 3;
            if self.voices[i].control & SYNC != 0 && self.voices[prev].rose {
                self.voices[i].acc = 0;
            }
        }
        let (mut direct, mut filtered) = (0.0, 0.0);
        for i in 0..3 {
            let prev = self.voices[(i + 2) % 3].acc;
            let v = &self.voices[i];
            let out = (v.wave(prev) as f32 - 2048.0) / 2048.0 * v.env.level as f32 / 255.0 * v.level;
            if self.route & (1 << i) != 0 {
                filtered += out;
            } else {
                direct += out;
            }
        }
        // the state-variable filter, kept in bounds at any resonance
        let high = filtered - self.low - self.damp * self.band;
        self.band = (self.band + self.f * high).clamp(-4.0, 4.0);
        self.low = (self.low + self.f * self.band).clamp(-4.0, 4.0);
        let mut f = 0.0;
        if self.mode & LOW != 0 {
            f += self.low;
        }
        if self.mode & BAND != 0 {
            f += self.band;
        }
        if self.mode & HIGH != 0 {
            f += high;
        }
        (direct + f) / 3.0
    }

    /// Every voice is silent and stays so: the chip need not run (its
    /// oscillators stop too, which no one hears).
    pub fn idle(&self) -> bool {
        (0..3).all(|v| self.quiet(v))
    }

    /// The voice is silent and stays so (released to zero).
    pub fn quiet(&self, v: usize) -> bool {
        let e = &self.voices[v].env;
        e.stage == Stage::Release && e.level == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn render(sid: &mut Sid, n: usize) -> Vec<f32> {
        (0..n).map(|_| sid.sample()).collect()
    }

    fn note(sid: &mut Sid, wave: u8) {
        sid.set_hz(0, 440.0);
        sid.set_adsr(0, 0x22, 0xA8);
        sid.set_control(0, wave | GATE);
    }

    #[test]
    fn the_same_input_gives_the_same_output() {
        let play = || {
            let mut sid = Sid::new(RATE);
            note(&mut sid, PULSE | SAW);
            sid.set_hz(1, 220.0);
            sid.set_control(1, NOISE | GATE);
            sid.route = 2;
            sid.set_filter(900, 12);
            render(&mut sid, 4800)
        };
        let (a, b) = (play(), play());
        assert_eq!(a, b);
        assert!(a.iter().any(|s| s.abs() > 0.05), "it is not silent");
    }

    /// The attack takes 256 steps of the rate table's period: attack 2 is
    /// 63 cycles a step, about 16 ms; attack 9 about 250 ms.
    #[test]
    fn the_attack_takes_the_time_of_the_table() {
        for (a, ms) in [(2u8, 16.4f64), (9, 250.0), (11, 800.0)] {
            let mut sid = Sid::new(RATE);
            sid.set_adsr(0, a << 4, 0xF0);
            sid.set_control(0, TRI | GATE);
            let mut n = 0;
            while sid.voices[0].env.level < 0xFF && n < RATE as usize * 2 {
                sid.sample();
                n += 1;
            }
            let took = n as f64 * 1000.0 / RATE as f64;
            let want = 255.0 * RATES[a as usize] as f64 / CLOCK * 1000.0;
            assert!((took - want).abs() < want * 0.03 + 0.2, "attack {a}: {took} ms, table {want} ms (about {ms})");
        }
    }

    /// A decay stops at the sustain level, and a release goes to zero,
    /// slower near the bottom (the exponential steps).
    #[test]
    fn decay_stops_at_sustain_and_release_goes_to_zero() {
        let mut sid = Sid::new(RATE);
        sid.set_adsr(0, 0x02, 0x84);
        sid.set_control(0, PULSE | GATE);
        render(&mut sid, RATE as usize);
        assert_eq!(sid.voices[0].env.level, 0x88);
        sid.set_control(0, PULSE);
        render(&mut sid, RATE as usize / 2);
        assert!(sid.quiet(0));
    }

    /// The noise register: its first output from the seed, and its full
    /// period of 2^23 - 1 steps.
    #[test]
    fn the_noise_register_runs_its_whole_sequence() {
        assert_eq!(lfsr_out(NOISE_SEED), 0xFC);
        let mut r = lfsr_step(NOISE_SEED);
        assert_eq!(r, 0x7F_FFF0, "bits 22 and 17 of the seed are both set: a new 0");
        let mut n = 1u32;
        while r != NOISE_SEED {
            r = lfsr_step(r);
            n += 1;
            assert!(n <= 1 << 23);
        }
        assert_eq!(n, (1 << 23) - 1);
    }

    /// At full resonance and any cutoff, a loud square stays finite and
    /// bounded through the filter.
    #[test]
    fn the_filter_is_stable_at_full_resonance() {
        for cutoff in [0u16, 300, 1024, 2047] {
            let mut sid = Sid::new(RATE);
            sid.set_hz(0, 110.0);
            sid.set_adsr(0, 0x00, 0xF0);
            sid.set_control(0, PULSE | GATE);
            sid.route = 1;
            for mode in [LOW, BAND, HIGH, LOW | BAND | HIGH] {
                sid.mode = mode;
                sid.set_filter(cutoff, 15);
                let out = render(&mut sid, RATE as usize / 4);
                assert!(out.iter().all(|s| s.is_finite() && s.abs() < 3.0), "cutoff {cutoff} mode {mode}");
            }
        }
    }

    /// Ring modulation changes the triangle; hard sync locks a voice to
    /// the one before.
    #[test]
    fn ring_and_sync_change_the_sound() {
        let play = |control: u8| {
            let mut sid = Sid::new(RATE);
            sid.set_hz(0, 150.0);
            sid.set_hz(1, 410.0);
            sid.set_adsr(1, 0x00, 0xF0);
            sid.set_control(0, TRI);
            sid.set_control(1, control | GATE);
            render(&mut sid, 2400)
        };
        let plain = play(TRI);
        assert_ne!(plain, play(TRI | RING));
        assert_ne!(play(SAW), play(SAW | SYNC));
    }
}
