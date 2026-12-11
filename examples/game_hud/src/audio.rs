//! The game's sound: SID-style chips (sid.rs) on an rf-audio output
//! stream. Each sound effect is an "instrument": a small program that runs
//! a hundred times a second and sets a voice's registers (pitch sweeps,
//! arpeggios, pulse width sweeps, noise bursts, filter sweeps), as the
//! sound effects of 8-bit games were made. The game only counts the sounds
//! it wants (`Game::sfx`); each frame this sends them to the audio thread
//! through a lock-free queue, and the audio thread runs the chips.
//!
//! The chips: the first plays the loops (the crush shield's slow pulse
//! width drone, soft and low-passed, only while the shield is on), three
//! play the
//! effects (nine voices, a filter each), and the fifth plays the music
//! (music.rs: a title track and a battle track of our own; N turns it off
//! and on). The effects never take the music's voices, nor it theirs.
//!
//! The stream has the `Ambient` category (docs/audio.md): on a phone the
//! music of other apps goes on and the silent switch mutes the game, as a
//! web page's sounds in Safari. Where there is no sound device the game
//! runs silent.

#![cfg_attr(not(feature = "sound"), allow(dead_code))]

use crate::game::Sfx;
use crate::music::Player;
use crate::sid::{BAND, GATE, HIGH, LOW, NOISE, PULSE, SAW, Sid, TRI};

/// What the game asks of the audio thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Play a sound, this many semitones higher.
    Play(Sfx, f32),
    Hum(bool),
    Music(bool),
    Mute(bool),
    /// The volume of the effects (with the loops) and of the music, 0 to
    /// 100 percent.
    Volume(u8, u8),
    /// The track the screen wants: 0 the title, 1 the battle, `None`
    /// silence (game over). A change waits for the end of a bar; silence
    /// fades out.
    Track(Option<u8>),
    /// The waves' heat for the music, 0 to 3.
    Heat(u8),
}

// ---- instruments --------------------------------------------------------

/// A sound effect as a program for one voice, run at `TICK` Hz.
pub struct Patch {
    /// The waveform bits, the attack and decay, the sustain and release.
    wave: u8,
    ad: u8,
    sr: u8,
    /// The start pitch in Hz, and what each tick multiplies it by.
    hz: f32,
    slide: f32,
    /// Semitones played in turn, each for `arp_ticks` ticks (a fast
    /// arpeggio), round and round.
    arp: &'static [i8],
    arp_ticks: u8,
    /// The pulse width (0 to 4095) and its change each tick (it bounces
    /// between 0x100 and 0xF00).
    pw: u16,
    pw_step: i16,
    /// Ticks with noise at the start (a click or a hit before the tone).
    noise: u8,
    /// Ticks the gate stays on, and ticks before the voice is free.
    gate: u8,
    len: u8,
    /// The filter: a start cutoff (0: not filtered), its change each tick,
    /// the resonance and the mode.
    cut: u16,
    cut_step: i16,
    res: u8,
    mode: u8,
    /// How loud in the mix.
    level: f32,
    /// Ticks before it starts (a layer that comes after the first, such
    /// as a pump's click after a shot).
    wait: u8,
}

const BASE: Patch = Patch { wait: 0, wave: PULSE, ad: 0x00, sr: 0x08, hz: 440.0, slide: 1.0, arp: &[], arp_ticks: 1, pw: 0x800, pw_step: 0, noise: 0, gate: 4, len: 12, cut: 0, cut_step: 0, res: 0, mode: LOW, level: 0.5 };

/// Instrument programs run this many times a second.
const TICK: u32 = 100;

/// The layers a sound has over its main instrument, each on a voice of
/// its own: a weapon's crack over its body, a thump under a boom.
pub fn layers(s: Sfx) -> &'static [&'static Patch] {
    // the carbine's crack: a short burst of high noise
    const CARBINE_CRACK: Patch = Patch { wave: NOISE, hz: 7000.0, slide: 0.8, sr: 0x02, gate: 1, len: 4, level: 0.75, ..BASE };
    // the scattergun's low triangle thump, and the pump's two clicks
    const SCATTER_THUMP: Patch = Patch { wave: TRI, hz: 160.0, slide: 0.87, sr: 0x09, gate: 5, len: 25, level: 1.0, ..BASE };
    const PUMP_BACK: Patch = Patch { wait: 30, pw: 0x100, hz: 2400.0, noise: 1, sr: 0x02, gate: 1, len: 3, level: 0.45, ..BASE };
    const PUMP_FORE: Patch = Patch { wait: 37, pw: 0x100, hz: 1900.0, noise: 1, sr: 0x02, gate: 1, len: 3, level: 0.5, ..BASE };
    // a low thump under a rocket's launch and under the rail's crack
    const ROCKET_THUMP: Patch = Patch { wave: TRI, hz: 110.0, slide: 0.9, sr: 0x08, gate: 4, len: 20, level: 0.8, ..BASE };
    const RAIL_THUMP: Patch = Patch { wave: TRI, hz: 90.0, slide: 0.92, sr: 0x09, gate: 6, len: 30, level: 0.9, ..BASE };
    match s {
        Sfx::Carbine => &[&CARBINE_CRACK],
        Sfx::Scatter => &[&SCATTER_THUMP, &PUMP_BACK, &PUMP_FORE],
        Sfx::Rocket => &[&ROCKET_THUMP],
        Sfx::Rail => &[&RAIL_THUMP],
        _ => &[],
    }
}

/// The main instrument of each sound. Lasers sweep down on a pulse; blasts
/// are noise through a falling filter; level up and unlock are fast
/// arpeggios.
pub fn patch(s: Sfx) -> &'static Patch {
    // the carbine's body: a pulse blip that drops fast through a filter
    // that closes at once; under 90 ms, so a burst stays clean
    const CARBINE: Patch = Patch { pw: 0x380, hz: 1250.0, slide: 0.74, noise: 1, sr: 0x05, gate: 4, len: 8, cut: 2047, cut_step: -260, res: 5, level: 1.0, ..BASE };
    // the scattergun's boom: long noise through a falling low pass
    const SCATTER: Patch = Patch { wave: NOISE, hz: 2200.0, slide: 0.95, sr: 0x0A, gate: 3, len: 35, cut: 2047, cut_step: -60, res: 6, level: 1.0, ..BASE };
    const RICOCHET: Patch = Patch { wave: TRI, hz: 1600.0, slide: 0.95, arp: &[0, 12], gate: 6, len: 16, level: 1.2, ..BASE };
    // the LMG: the carbine's blip, lower and shorter, one voice (it fires
    // 13 a second)
    const LMG: Patch = Patch { pw: 0x500, hz: 820.0, slide: 0.76, noise: 1, sr: 0x04, gate: 3, len: 6, level: 0.9, ..BASE };
    const RAIL: Patch = Patch { wave: SAW, noise: 2, hz: 2400.0, slide: 0.8, sr: 0x0A, gate: 8, len: 45, cut: 2047, cut_step: -45, res: 10, level: 0.95, ..BASE };
    const BEAM: Patch = Patch { pw: 0x200, pw_step: 140, hz: 180.0, arp: &[0, 7], gate: 9, len: 12, level: 0.75, ..BASE };
    const SWARM: Patch = Patch { pw: 0x400, pw_step: 60, hz: 420.0, slide: 1.06, gate: 10, len: 22, level: 0.85, ..BASE };
    const ARC: Patch = Patch { wave: NOISE, hz: 6000.0, slide: 0.97, gate: 6, len: 18, cut: 1800, cut_step: -60, res: 12, mode: BAND, level: 1.3, ..BASE };
    const BOUNCE: Patch = Patch { wave: TRI, hz: 2600.0, slide: 0.97, gate: 2, len: 7, level: 0.25, ..BASE };
    const HIT: Patch = Patch { wave: NOISE, hz: 3200.0, sr: 0x04, gate: 1, len: 5, level: 0.15, ..BASE };
    const CRIT: Patch = Patch { hz: 1760.0, arp: &[0, 12], gate: 3, len: 8, level: 0.25, ..BASE };
    const KILL: Patch = Patch { wave: NOISE, hz: 1300.0, slide: 0.9, sr: 0x07, gate: 3, len: 25, cut: 1400, cut_step: -50, res: 4, level: 0.6, ..BASE };
    const BIG_KILL: Patch = Patch { wave: NOISE, hz: 600.0, slide: 0.95, sr: 0x0A, gate: 6, len: 70, cut: 1300, cut_step: -16, res: 8, level: 0.9, ..BASE };
    const EXPLODE: Patch = Patch { wave: NOISE, hz: 900.0, sr: 0x09, gate: 4, len: 45, cut: 1500, cut_step: -35, res: 5, level: 0.8, ..BASE };
    const RELOAD: Patch = Patch { wave: NOISE, hz: 4200.0, arp: &[0, 0, 0, 0, 0, -24, -24], sr: 0x04, gate: 7, len: 10, level: 0.3, ..BASE };
    const LOADED: Patch = Patch { wave: TRI, hz: 880.0, arp: &[0, 12], arp_ticks: 2, noise: 1, gate: 4, len: 10, level: 0.4, ..BASE };
    const DRY: Patch = Patch { pw: 0x100, hz: 3000.0, sr: 0x02, gate: 1, len: 3, level: 0.25, ..BASE };
    const HURT: Patch = Patch { wave: SAW, hz: 330.0, slide: 0.93, arp: &[0, 1], gate: 10, len: 22, level: 0.55, ..BASE };
    const SHIELD_ON: Patch = Patch { pw: 0x200, pw_step: 100, hz: 200.0, slide: 1.06, ad: 0x20, sr: 0x88, gate: 25, len: 45, cut: 400, cut_step: 40, res: 10, level: 0.35, ..BASE };
    const SHIELD_OFF: Patch = Patch { hz: 800.0, slide: 0.94, sr: 0x88, gate: 18, len: 32, level: 0.3, ..BASE };
    const CRUSH: Patch = Patch { wave: NOISE, hz: 420.0, sr: 0x05, gate: 2, len: 9, cut: 600, res: 6, level: 0.5, ..BASE };
    const PULSE_FX: Patch = Patch { wave: TRI, hz: 130.0, slide: 0.97, noise: 2, sr: 0x0A, gate: 12, len: 45, level: 0.8, ..BASE };
    const DASH: Patch = Patch { wave: NOISE, hz: 1500.0, slide: 1.08, sr: 0x06, gate: 6, len: 16, cut: 500, cut_step: 80, res: 4, mode: HIGH, level: 0.5, ..BASE };
    const LEVEL_UP: Patch = Patch { pw: 0x800, hz: 523.25, arp: &[0, 4, 7, 12, 16, 19, 24], arp_ticks: 2, sr: 0x89, gate: 30, len: 50, level: 0.5, ..BASE };
    const UNLOCK: Patch = Patch { pw: 0x400, pw_step: 50, hz: 392.0, arp: &[0, 7, 12, 16, 19, 24, 28, 31, 36], arp_ticks: 2, sr: 0x89, gate: 40, len: 70, level: 0.55, ..BASE };
    const PICKUP: Patch = Patch { wave: TRI, hz: 1046.5, arp: &[0, 7, 12], arp_ticks: 2, gate: 6, len: 14, level: 0.45, ..BASE };
    const WAVE: Patch = Patch { wave: SAW, hz: 220.0, arp: &[0, 0, 0, 5, 5, 5, 7, 7, 7, 12], arp_ticks: 3, sr: 0x99, gate: 30, len: 55, cut: 500, cut_step: 30, res: 8, level: 0.55, ..BASE };
    const ENEMY_SHOT: Patch = Patch { hz: 700.0, slide: 0.93, gate: 3, len: 9, level: 0.2, ..BASE };
    // a charger winds up: short and under the weapons
    const CHARGE: Patch = Patch { wave: SAW, hz: 110.0, slide: 1.07, sr: 0x84, gate: 10, len: 16, cut: 700, cut_step: 30, res: 4, level: 0.22, ..BASE };
    const SWITCH: Patch = Patch { hz: 1200.0, arp: &[0, 5], gate: 2, len: 5, level: 0.28, ..BASE };
    const ROCKET: Patch = Patch { wave: NOISE, hz: 900.0, ad: 0x20, sr: 0x08, gate: 10, len: 50, cut: 300, cut_step: 25, res: 4, mode: BAND, level: 1.1, ..BASE };
    const ROCKET_BLAST: Patch = Patch { wave: NOISE, hz: 520.0, slide: 0.97, sr: 0x0B, gate: 10, len: 90, cut: 2047, cut_step: -22, res: 11, level: 1.0, ..BASE };
    const MINE_DROP: Patch = Patch { wave: TRI, hz: 220.0, slide: 0.9, gate: 3, len: 12, level: 1.1, ..BASE };
    const MINE_BEEP: Patch = Patch { hz: 1975.5, gate: 2, len: 5, level: 0.2, ..BASE };
    const MINE_BLAST: Patch = Patch { wave: NOISE, hz: 450.0, sr: 0x0B, gate: 8, len: 80, cut: 2000, cut_step: -25, res: 10, level: 1.0, ..BASE };
    const CORE_BLAST: Patch = Patch { wave: NOISE, hz: 320.0, slide: 0.98, sr: 0x0B, gate: 10, len: 90, cut: 1600, cut_step: -18, res: 13, level: 1.0, ..BASE };
    const CHAIN: Patch = Patch { wave: TRI, hz: 660.0, arp: &[0, 12], gate: 6, len: 15, level: 0.5, ..BASE };
    // a zealot lights its fuse: a short rising blip, quiet (it sounded
    // like the crush shield starting, and a crowd stacked it)
    const FUSE: Patch = Patch { pw: 0x600, hz: 600.0, slide: 1.06, sr: 0x83, gate: 8, len: 12, level: 0.16, ..BASE };
    const ZAP: Patch = Patch { wave: NOISE, hz: 8000.0, slide: 0.9, gate: 4, len: 14, cut: 1500, res: 14, mode: BAND, level: 0.55, ..BASE };
    // a tether forms: a short, quiet crackle (no loop)
    const LINK: Patch = Patch { wave: NOISE, hz: 5000.0, arp: &[0, 7, -5, 12], sr: 0x03, gate: 4, len: 10, cut: 1200, cut_step: 60, res: 8, mode: BAND, level: 0.22, ..BASE };
    match s {
        Sfx::Carbine => &CARBINE,
        Sfx::Scatter => &SCATTER,
        Sfx::Ricochet => &RICOCHET,
        Sfx::Lmg => &LMG,
        Sfx::Rail => &RAIL,
        Sfx::Beam => &BEAM,
        Sfx::Swarm => &SWARM,
        Sfx::Arc => &ARC,
        Sfx::Bounce => &BOUNCE,
        Sfx::Hit => &HIT,
        Sfx::Crit => &CRIT,
        Sfx::Kill => &KILL,
        Sfx::BigKill => &BIG_KILL,
        Sfx::Explode => &EXPLODE,
        Sfx::Reload => &RELOAD,
        Sfx::Loaded => &LOADED,
        Sfx::Dry => &DRY,
        Sfx::Hurt => &HURT,
        Sfx::ShieldOn => &SHIELD_ON,
        Sfx::ShieldOff => &SHIELD_OFF,
        Sfx::Crush => &CRUSH,
        Sfx::Pulse => &PULSE_FX,
        Sfx::Dash => &DASH,
        Sfx::LevelUp => &LEVEL_UP,
        Sfx::Unlock => &UNLOCK,
        Sfx::Pickup => &PICKUP,
        Sfx::Wave => &WAVE,
        Sfx::EnemyShot => &ENEMY_SHOT,
        Sfx::Charge => &CHARGE,
        Sfx::Switch => &SWITCH,
        Sfx::Rocket => &ROCKET,
        Sfx::RocketBlast => &ROCKET_BLAST,
        Sfx::MineDrop => &MINE_DROP,
        Sfx::MineBeep => &MINE_BEEP,
        Sfx::MineBlast => &MINE_BLAST,
        Sfx::CoreBlast => &CORE_BLAST,
        Sfx::Chain => &CHAIN,
        Sfx::Fuse => &FUSE,
        Sfx::Zap => &ZAP,
        Sfx::Link => &LINK,
    }
}

/// The fewest ticks between two starts of a sound that many enemies can
/// ask for at once (0: no limit).
fn gap(s: Sfx) -> u32 {
    match s {
        Sfx::Fuse => 30,
        Sfx::Charge | Sfx::Link => 20,
        Sfx::MineBeep | Sfx::EnemyShot | Sfx::Zap => 15,
        _ => 0,
    }
}

/// A patch that plays on an effect voice now.
#[derive(Clone, Copy)]
struct Playing {
    patch: &'static Patch,
    tick: u16,
    hz: f32,
    shift: f32,
    pw: i32,
    cut: i32,
}

fn semis(base: f32, n: f32) -> f32 {
    base * (n / 12.0).exp2()
}

// ---- the board: the chips and their drivers -------------------------------

/// The busses' gains (see `sample`).
const FX_BUS: f32 = 2.4;
const MUSIC_BUS: f32 = 0.4;

const LOOPS: usize = 0;
const FX: [usize; 3] = [1, 2, 3];
const MUSIC: usize = 4;

/// All the chips and what plays on them. Plain data: it is made on the
/// app's thread and moved to the audio thread, which only calls `command`
/// and `sample` (no allocation).
pub struct Board {
    chips: [Sid; 5],
    /// What plays on each effect voice, chip by chip.
    playing: [[Option<Playing>; 3]; 3],
    /// Samples to the next instrument tick, and samples a tick.
    to_tick: u32,
    tick_len: u32,
    hum: bool,
    hum_pw: i32,
    hum_up: bool,
    /// The music is on (N), the track the screen wants, the player and
    /// the music's fade (0 to 1).
    music: bool,
    want: Option<u8>,
    player: Option<Player>,
    fade: f32,
    heat: u8,
    /// Samples the music chip made (for the test that volume 0 costs
    /// nothing).
    #[cfg(test)]
    music_samples: u32,
    muted: bool,
    /// The gains of the effects (and loops) and of the music.
    fx_gain: f32,
    music_gain: f32,
    /// Ticks since start, to find the oldest voice to take.
    now: u32,
    /// The tick each sound last started, to keep a gap between the
    /// sounds a crowd of enemies asks for (see `gap`).
    last_start: [u32; Sfx::COUNT],
}

impl Board {
    pub fn new(rate: u32) -> Board {
        let mut b = Board {
            chips: std::array::from_fn(|_| Sid::new(rate)),
            playing: [[None; 3]; 3],
            to_tick: 0,
            tick_len: (rate / TICK).max(1),
            hum: false,
            hum_pw: 0x200,
            hum_up: true,
            music: false,
            want: None,
            player: None,
            fade: 1.0,
            heat: 0,
            #[cfg(test)]
            music_samples: 0,
            muted: false,
            fx_gain: 0.8,
            music_gain: 0.6,
            now: 0,
            last_start: [u32::MAX; Sfx::COUNT],
        };
        // the loops' chip: voice 0 the crush shield's hum, soft and
        // through a low pass; it fades in (attack 10, a quarter second)
        // and out (release 9, about three quarters of a second)
        let l = &mut b.chips[LOOPS];
        l.set_hz(0, 55.0);
        l.set_adsr(0, 0xA0, 0xF9);
        l.voices[0].level = 0.16;
        l.route = 1;
        l.set_filter(300, 4);
        Player::setup(&mut b.chips[MUSIC]);
        b
    }

    pub fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(s, shift) => {
                // a sound that many enemies make starts at most once in
                // its gap: a crowd does not stack it
                let last = self.last_start[s as usize];
                if last != u32::MAX && self.now.wrapping_sub(last) < gap(s) {
                    return;
                }
                self.last_start[s as usize] = self.now;
                self.play(patch(s), shift);
                for &p in layers(s) {
                    self.play(p, shift);
                }
            }
            Cmd::Hum(on) => {
                self.hum = on;
                self.chips[LOOPS].set_control(0, if on { PULSE | GATE } else { PULSE });
            }
            Cmd::Music(on) => self.music = on,
            Cmd::Track(t) => self.want = t,
            Cmd::Heat(h) => self.heat = h.min(3),
            Cmd::Mute(on) => self.muted = on,
            Cmd::Volume(fx, music) => (self.fx_gain, self.music_gain) = (fx.min(100) as f32 / 100.0, music.min(100) as f32 / 100.0),
        }
    }

    /// Start `p` on a free effect voice; a filtered sound takes a chip
    /// whose filter is free. With no free voice, the oldest sound stops.
    fn play(&mut self, p: &'static Patch, shift: f32) {
        let filtered = p.cut > 0;
        let busy_filter = |row: &[Option<Playing>; 3]| row.iter().flatten().any(|q| q.patch.cut > 0);
        let mut best: Option<(usize, usize, u32)> = None;
        for c in 0..3 {
            if filtered && busy_filter(&self.playing[c]) {
                continue;
            }
            for v in 0..3 {
                let score = match &self.playing[c][v] {
                    None => u32::MAX,
                    Some(q) => q.tick as u32,
                };
                if best.is_none_or(|b| score > b.2) {
                    best = Some((c, v, score));
                }
            }
        }
        // every filter busy: take the oldest filtered sound's voice
        let (c, v) = match best {
            Some((c, v, _)) => (c, v),
            None => {
                let mut pick = (0, 0, 0);
                for c in 0..3 {
                    for v in 0..3 {
                        if let Some(q) = &self.playing[c][v]
                            && q.patch.cut > 0
                            && q.tick as u32 >= pick.2
                        {
                            pick = (c, v, q.tick as u32);
                        }
                    }
                }
                (pick.0, pick.1)
            }
        };
        if filtered {
            // the chip's filter is this sound's now
            for q in self.playing[c].iter_mut() {
                if q.is_some_and(|q| q.patch.cut > 0) {
                    *q = None;
                }
            }
        }
        let chip = &mut self.chips[FX[c]];
        chip.set_control(v, 0);
        chip.set_adsr(v, p.ad, p.sr);
        chip.voices[v].level = p.level;
        // its program starts at the next tick
        self.playing[c][v] = Some(Playing { patch: p, tick: 0, hz: p.hz, shift, pw: p.pw as i32, cut: p.cut as i32 });
    }

    /// One tick of the program of effect voice `v` of chip `c`.
    fn run_voice(&mut self, c: usize, v: usize) {
        let Some(q) = &mut self.playing[c][v] else { return };
        let p = q.patch;
        let chip = &mut self.chips[FX[c]];
        if q.tick < p.wait as u16 {
            // a later layer waits, silent
            q.tick += 1;
            return;
        }
        let q_tick = q.tick - p.wait as u16;
        if q_tick >= p.len as u16 {
            chip.set_control(v, p.wave);
            if q_tick >= p.len as u16 + 40 || chip.quiet(v) {
                self.playing[c][v] = None;
            }
            q_tick_up(&mut self.playing[c][v]);
            return;
        }
        let step = if p.arp.is_empty() { 0.0 } else { p.arp[(q_tick as usize / p.arp_ticks.max(1) as usize) % p.arp.len()] as f32 };
        chip.set_hz(v, semis(q.hz, step + q.shift));
        q.hz *= p.slide;
        chip.voices[v].pw = q.pw.clamp(0, 0xFFF) as u16;
        q.pw += p.pw_step as i32;
        if q.pw > 0xF00 || q.pw < 0x100 {
            // a pulse width sweep bounces
            q.pw = q.pw.clamp(0x100, 0xF00);
        }
        let wave = if (q_tick as u8) < p.noise { NOISE } else { p.wave };
        let gate = if q_tick < p.gate as u16 { GATE } else { 0 };
        chip.set_control(v, wave | gate);
        if p.cut > 0 {
            chip.route |= 1 << v;
            chip.mode = p.mode;
            chip.set_filter(q.cut.clamp(0, 2047) as u16, p.res);
            q.cut += p.cut_step as i32;
        } else {
            chip.route &= !(1 << v);
        }
        q.tick += 1;
    }

    /// One tick of every program, the loops and the music.
    fn tick(&mut self) {
        self.now = self.now.wrapping_add(1);
        for c in 0..3 {
            for v in 0..3 {
                self.run_voice(c, v);
            }
        }
        if self.hum {
            // the drone: its pulse width sweeps slowly up and down
            self.hum_pw += if self.hum_up { 14 } else { -14 };
            if !(0x200..=0xE00).contains(&self.hum_pw) {
                self.hum_up = !self.hum_up;
            }
            self.chips[LOOPS].voices[0].pw = self.hum_pw.clamp(0, 0xFFF) as u16;
        }
        self.music_tick();
    }

    /// The music, one tick: start the track wanted; change track at the
    /// end of a bar; fade out to silence (game over, or N), then let the
    /// voices go so the chip rests.
    fn music_tick(&mut self) {
        let want = if self.music { self.want } else { None };
        match (&mut self.player, want) {
            (None, Some(t)) => {
                (self.player, self.fade) = (Some(Player::new(t as usize)), 1.0);
            }
            (Some(p), Some(t)) if p.track != t as usize && p.on_bar() => {
                *p = Player::new(t as usize);
                self.fade = 1.0;
            }
            (Some(_), None) => {
                self.fade -= 1.0 / 150.0;
                if self.fade <= 0.0 {
                    (self.player, self.fade) = (None, 1.0);
                    for v in 0..3 {
                        let c = self.chips[MUSIC].voices[v].control & !GATE;
                        self.chips[MUSIC].set_control(v, c);
                    }
                }
            }
            _ => {}
        }
        if let Some(p) = &mut self.player {
            p.heat = self.heat;
            p.tick(&mut self.chips[MUSIC]);
        }
    }

    /// The next sample of the mix.
    pub fn sample(&mut self) -> f32 {
        if self.to_tick == 0 {
            self.to_tick = self.tick_len;
            self.tick();
        }
        self.to_tick -= 1;
        if self.muted {
            return 0.0;
        }
        // a chip with every voice silent, or at volume 0, costs nothing
        let mut s = 0.0;
        for (i, c) in self.chips.iter_mut().enumerate() {
            // the busses: a chip's voices are a third each of its output,
            // so the effects (one or two voices a sound) are raised and
            // the music (three voices at once) is lowered
            let gain = if i == MUSIC { self.music_gain * self.fade * MUSIC_BUS } else { self.fx_gain * FX_BUS };
            if gain > 0.0 && !c.idle() {
                #[cfg(test)]
                if i == MUSIC {
                    self.music_samples += 1;
                }
                s += c.sample() * gain;
            }
        }
        // a soft limit: loud moments round off instead of clipping
        s / (1.0 + 0.6 * s.abs())
    }
}

fn q_tick_up(q: &mut Option<Playing>) {
    if let Some(q) = q {
        q.tick += 1;
    }
}

// ---- the stream -----------------------------------------------------------

#[cfg(feature = "sound")]
mod stream {
    use super::{Board, Cmd};
    use crate::game::{Game, Sfx};
    use rf_audio::rt::{Producer, ring};
    use rf_audio::{AudioCategory, Host, Stream, StreamConfig};

    /// The open sound: the stream and the queue to its board.
    pub struct Audio {
        _stream: Stream,
        _host: Host,
        queue: Producer<Cmd>,
        hum: bool,
        music: bool,
        muted: bool,
        volume: (u8, u8),
        track: Option<Option<u8>>,
        heat: u8,
        seed: u32,
    }

    impl Audio {
        /// The system's default output, or `None` (and the game is silent)
        /// when there is none.
        pub fn open() -> Option<Audio> {
            let host = Host::new().map_err(|e| eprintln!("game-hud: no sound: {e}")).ok()?;
            let config = StreamConfig { category: AudioCategory::Ambient, name: "game-hud".into(), ..Default::default() };
            let (queue, mut commands) = ring::<Cmd>(256);
            let stream = host
                .open_output(&config, move |info| {
                    let mut board = Board::new(info.sample_rate);
                    Box::new(move |out: &mut [f32], channels: usize, _: &rf_audio::CallbackInfo| {
                        while let Some(cmd) = commands.pop() {
                            board.command(cmd);
                        }
                        for frame in out.chunks_mut(channels.max(1)) {
                            let s = board.sample();
                            frame.iter_mut().for_each(|x| *x = s);
                        }
                    })
                })
                .map_err(|e| eprintln!("game-hud: no sound: {e}"))
                .ok()?;
            Some(Audio { _stream: stream, _host: host, queue, hum: false, music: false, muted: false, volume: (80, 60), track: None, heat: 0, seed: 0x2545_F491 })
        }

        /// Send what the game asked for since the last frame: the sounds,
        /// the loops, the music and the mute. Sends nothing when nothing
        /// changed.
        pub fn update(&mut self, game: &mut Game) {
            for (cmd, state) in [
                (Cmd::Mute(game.muted), &mut self.muted),
                (Cmd::Music(game.music), &mut self.music),
                (Cmd::Hum(game.crushing && game.playing()), &mut self.hum),
            ] {
                let on = matches!(cmd, Cmd::Mute(true) | Cmd::Music(true) | Cmd::Hum(true));
                if on != *state && self.queue.push(cmd).is_ok() {
                    *state = on;
                }
            }
            // the title track on the title screen, the battle in play (and
            // under the menus), silence at game over
            let track = match game.mode {
                crate::game::Mode::Title => Some(0),
                crate::game::Mode::Over => None,
                _ => Some(1),
            };
            if self.track != Some(track) && self.queue.push(Cmd::Track(track)).is_ok() {
                self.track = Some(track);
            }
            let heat = (game.wave.saturating_sub(1) / 3).min(3) as u8;
            if heat != self.heat && self.queue.push(Cmd::Heat(heat)).is_ok() {
                self.heat = heat;
            }
            let volume = (game.sfx_volume, game.music_volume);
            if volume != self.volume && self.queue.push(Cmd::Volume(volume.0, volume.1)).is_ok() {
                self.volume = volume;
            }
            for (i, n) in game.sfx.iter_mut().enumerate() {
                if *n == 0 {
                    continue;
                }
                *n = 0;
                let s = Sfx::ALL[i];
                // each link of a chain a step higher
                let shift = match s {
                    Sfx::Chain => game.chain.min(12) as f32,
                    // each shot a little higher or lower, so a burst does
                    // not drone
                    Sfx::Carbine | Sfx::Lmg | Sfx::Scatter | Sfx::Ricochet | Sfx::Swarm | Sfx::Rocket | Sfx::EnemyShot => {
                        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        ((self.seed >> 16) as f32 / 65536.0 - 0.5) * 1.2
                    }
                    _ => 0.0,
                };
                let _ = self.queue.push(Cmd::Play(s, shift));
            }
        }
    }
}

#[cfg(feature = "sound")]
pub use stream::Audio;

/// Without the feature `sound`: no sound.
#[cfg(not(feature = "sound"))]
pub struct Audio;

#[cfg(not(feature = "sound"))]
impl Audio {
    pub fn open() -> Option<Audio> {
        None
    }
    pub fn update(&mut self, game: &mut crate::game::Game) {
        game.sfx = [0; Sfx::COUNT];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn run(b: &mut Board, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize).map(|_| b.sample()).collect()
    }

    /// Every sound plays: not silent, under full scale, and its voice is
    /// free again a moment after it ends.
    #[test]
    fn every_sound_plays_and_ends() {
        for s in Sfx::ALL {
            let mut b = Board::new(RATE);
            b.command(Cmd::Play(s, 0.0));
            let out = run(&mut b, 0.5);
            let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.02 && peak <= 1.0, "{s:?}: peak {peak}");
            run(&mut b, 1.5);
            assert!(b.playing.iter().flatten().all(|q| q.is_none()), "{s:?} freed its voice");
        }
        for (i, s) in Sfx::ALL.iter().enumerate() {
            assert_eq!(*s as usize, i, "Sfx::ALL is in order");
        }
    }

    /// The same commands give the same samples.
    #[test]
    fn the_board_is_deterministic() {
        let play = || {
            let mut b = Board::new(RATE);
            b.command(Cmd::Music(true));
            b.command(Cmd::Track(Some(1)));
            b.command(Cmd::Hum(true));
            for s in [Sfx::Rail, Sfx::MineBlast, Sfx::Unlock] {
                b.command(Cmd::Play(s, 0.0));
            }
            run(&mut b, 0.4)
        };
        assert_eq!(play(), play());
    }

    /// Twelve sounds at once: nine voices play, the oldest give way, and
    /// two blasts with filters never share a chip's filter.
    #[test]
    fn many_sounds_share_the_voices() {
        let mut b = Board::new(RATE);
        for _ in 0..6 {
            b.command(Cmd::Play(Sfx::Lmg, 0.0));
            b.command(Cmd::Play(Sfx::RocketBlast, 0.0));
        }
        run(&mut b, 0.01);
        for row in &b.playing {
            assert!(row.iter().flatten().filter(|q| q.patch.cut > 0).count() <= 1);
        }
        assert_eq!(b.playing.iter().flatten().filter(|q| q.is_some()).count(), 9);
    }

    /// At volume 0 the effects are silent, the music still plays at its
    /// own volume; both at 0 is silence.
    #[test]
    fn the_volumes_scale_effects_and_music() {
        let loud = |fx: u8, music: u8| {
            let mut b = Board::new(RATE);
            b.command(Cmd::Volume(fx, music));
            b.command(Cmd::Music(true));
            b.command(Cmd::Track(Some(1)));
            b.command(Cmd::Play(Sfx::MineBlast, 0.0));
            run(&mut b, 0.4).iter().map(|s| s * s).sum::<f32>()
        };
        let (full, fx_off, none) = (loud(100, 100), loud(0, 100), loud(0, 0));
        assert!(full > fx_off && fx_off > 0.01, "{full} {fx_off}");
        assert_eq!(none, 0.0);
        assert!(loud(50, 0) < loud(100, 0));
    }

    /// Each track plays through its seam with no click: the largest step
    /// between two samples around the loop point is no larger than the
    /// largest step in the rest of the track.
    #[test]
    fn the_tracks_loop_without_a_click() {
        for t in 0..2u8 {
            let mut b = Board::new(RATE);
            (b.fx_gain, b.music_gain) = (0.0, 1.0);
            b.command(Cmd::Music(true));
            b.command(Cmd::Track(Some(t)));
            let ticks = crate::music::TRACKS[t as usize].ticks();
            let seam = (ticks * b.tick_len) as usize;
            let out = run(&mut b, seam as f32 / RATE as f32 + 0.5);
            let step = |w: &[f32]| w.windows(2).fold(0.0f32, |m, p| m.max((p[1] - p[0]).abs()));
            let around = step(&out[seam - 480..seam + 480]);
            let elsewhere = step(&out[RATE as usize..seam - RATE as usize]);
            assert!(around <= elsewhere + 1e-4, "track {t}: {around} at the seam, {elsewhere} elsewhere");
            assert!(out[seam..seam + 4800].iter().any(|s| s.abs() > 0.01), "track {t} goes on after the seam");
        }
    }

    /// The music: the same commands give the same samples; a change of
    /// track waits for the bar; at volume 0 the music chip does no work;
    /// game over fades it out and the chip rests.
    #[test]
    fn the_music_plays_changes_and_rests() {
        let play = || {
            let mut b = Board::new(RATE);
            b.command(Cmd::Music(true));
            b.command(Cmd::Track(Some(0)));
            run(&mut b, 1.0)
        };
        assert_eq!(play(), play());
        let mut b = Board::new(RATE);
        b.command(Cmd::Music(true));
        b.command(Cmd::Track(Some(0)));
        run(&mut b, 0.5);
        b.command(Cmd::Track(Some(1)));
        run(&mut b, 0.01);
        assert_eq!(b.player.as_ref().map(|p| p.track), Some(0), "not in the middle of a bar");
        run(&mut b, 2.0);
        assert_eq!(b.player.as_ref().map(|p| p.track), Some(1), "at the next bar");
        b.command(Cmd::Volume(80, 0));
        let before = b.music_samples;
        run(&mut b, 0.5);
        assert_eq!(b.music_samples, before, "volume 0: no work");
        b.command(Cmd::Volume(80, 60));
        b.command(Cmd::Track(None));
        run(&mut b, 3.0);
        assert!(b.player.is_none() && b.chips[MUSIC].idle(), "game over: faded out, the chip rests");
    }

    /// Mute is silence; the loops and the music start and stop.
    #[test]
    fn mute_loops_and_music() {
        let mut b = Board::new(RATE);
        b.command(Cmd::Hum(true));
        b.command(Cmd::Music(true));
        b.command(Cmd::Track(Some(1)));
        assert!(run(&mut b, 0.5).iter().any(|s| s.abs() > 0.02));
        b.command(Cmd::Mute(true));
        assert!(run(&mut b, 0.1).iter().all(|s| *s == 0.0));
        b.command(Cmd::Mute(false));
        for c in [Cmd::Hum(false), Cmd::Music(false)] {
            b.command(c);
        }
        let tail = run(&mut b, 3.0);
        assert!(tail[tail.len() - 4800..].iter().all(|s| s.abs() < 0.01), "all quiet again");
    }

    /// The mix at the default volumes (effects 80 %, music 60 %): each
    /// weapon's loudness (the RMS of its first tenth of a second) against
    /// the battle music's. Every weapon is heard over the music, and none
    /// is much louder than the rest.
    #[test]
    fn every_weapon_sits_over_the_music() {
        let rms = |x: &[f32]| (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
        let mut b = Board::new(RATE);
        b.command(Cmd::Music(true));
        b.command(Cmd::Track(Some(1)));
        run(&mut b, 8.0);
        let music = rms(&run(&mut b, 4.0));
        let mut loud = Vec::new();
        for s in [Sfx::Carbine, Sfx::Scatter, Sfx::Ricochet, Sfx::Rocket, Sfx::Lmg, Sfx::MineDrop, Sfx::Rail, Sfx::Beam, Sfx::Swarm, Sfx::Arc] {
            let mut b = Board::new(RATE);
            b.command(Cmd::Play(s, 0.0));
            loud.push((s, rms(&run(&mut b, 0.1))));
        }
        eprintln!("music rms {music:.4}; weapons: {loud:?}");
        for &(s, l) in &loud {
            assert!(l > music, "{s:?} at {l:.4} is under the music ({music:.4})");
            assert!(l < music * 4.0, "{s:?} at {l:.4} is far over the music ({music:.4})");
        }
    }

    /// A crowd of enemies that light their fuses or wind up at once
    /// starts each sound once in its gap.
    #[test]
    fn a_crowd_does_not_stack_enemy_cues() {
        let mut b = Board::new(RATE);
        for _ in 0..6 {
            b.command(Cmd::Play(Sfx::Fuse, 0.0));
            b.command(Cmd::Play(Sfx::Charge, 0.0));
        }
        let playing = |b: &Board| b.playing.iter().flatten().flatten().count();
        assert_eq!(playing(&b), 2, "one fuse, one wind-up");
        run(&mut b, 0.35);
        b.command(Cmd::Play(Sfx::Fuse, 0.0));
        assert!(b.playing.iter().flatten().flatten().any(|q| std::ptr::eq(q.patch, patch(Sfx::Fuse))), "after the gap it plays again");
    }

    /// What a second of sound costs on this machine, with every chip busy:
    /// the loops, the music and nine effects.
    /// `cargo test --release -p game-hud -- --ignored --nocapture synth_cost`
    #[test]
    #[ignore]
    fn synth_cost() {
        let mut b = Board::new(RATE);
        for c in [Cmd::Hum(true), Cmd::Music(true), Cmd::Track(Some(1))] {
            b.command(c);
        }
        let begin = renderfi::time::Instant::now();
        let mut sum = 0.0;
        for second in 0..10 {
            for s in [Sfx::MineBlast, Sfx::Unlock, Sfx::Rail, Sfx::Arc, Sfx::Lmg, Sfx::Beam, Sfx::Kill, Sfx::Swarm, Sfx::Zap] {
                b.command(Cmd::Play(s, second as f32));
            }
            sum += run(&mut b, 1.0).iter().sum::<f32>();
        }
        let ms = begin.elapsed().as_secs_f64() * 1000.0 / 10.0;
        eprintln!("synth cost: {ms:.2} ms of CPU per second of sound at {RATE} Hz, 5 chips ({:.2}% of one core) [{sum}]", ms / 10.0);
    }
}
