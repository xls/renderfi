//! The game's sound, with rf-audio: short clips made in code at start (no
//! sound files), one clip player track for each sound, and a loop for the
//! crush shield's hum. The game only counts the sounds it wants
//! (`Game::sfx`); each frame this plays them and clears the counts.
//!
//! The stream has the `Ambient` category (docs/audio.md): on a phone the
//! music of other apps goes on and the silent switch mutes the game, as a
//! web page's sounds in Safari. Where there is no sound device (or no host
//! yet, as on the web) the game runs silent.

use crate::game::{Game, Sfx};
use rf_audio::{AudioCategory, ChannelId, Clip, ClipPlayer, Host, Interp, Mixer, MixerConfig, PlayInfo, Source, Steal, Stream, StreamConfig};
use std::sync::Arc;

/// The open sound: the stream, its mixer, one track for each sound and
/// one for the hum.
pub struct Audio {
    _stream: Stream,
    _host: Host,
    mixer: Mixer,
    tracks: [ChannelId; Sfx::COUNT],
    hum: ChannelId,
    humming: bool,
    /// The tethers' buzz, while a tether holds.
    buzz: ChannelId,
    buzzing: bool,
    muted: bool,
    /// A small random number for the pitch of each shot.
    seed: u32,
}

impl Audio {
    /// The system's default output, or `None` (and the game is silent)
    /// when there is none.
    pub fn open() -> Option<Audio> {
        let host = Host::new().map_err(|e| eprintln!("game-hud: no sound: {e}")).ok()?;
        let config = StreamConfig { category: AudioCategory::Ambient, name: "game-hud".into(), ..Default::default() };
        let mut made = None;
        let stream = host
            .open_output(&config, |info| {
                let (mixer, processor) = Mixer::new(MixerConfig::for_stream(info));
                made = Some(mixer);
                Box::new(processor)
            })
            .map_err(|e| eprintln!("game-hud: no sound: {e}"))
            .ok()?;
        let mut mixer = made?;
        let rate = mixer.config().sample_rate;
        let mut tracks = [mixer.master(); Sfx::COUNT];
        for (i, sfx) in Sfx::ALL.iter().enumerate() {
            let samples = make(*sfx, rate);
            let clip = Arc::new(Clip::from_planar(rate, &[&samples]));
            let player = ClipPlayer { interp: Interp::Linear, max_voices: 8, max_starts: 16, steal: Steal::Oldest, ..ClipPlayer::new(clip) };
            tracks[i] = mixer.add_track(&format!("{sfx:?}"), Source::clip_player(player)).ok()?;
            let _ = mixer.set_gain(tracks[i], level(*sfx));
        }
        let hum = hum(rate);
        let frames = hum.len() as u64;
        let player = ClipPlayer { interp: Interp::Linear, max_voices: 1, max_starts: 4, steal: Steal::Oldest, ..ClipPlayer::new(Arc::new(Clip::from_planar(rate, &[&hum]))) };
        let hum = mixer.add_track("hum", Source::clip_player(player)).ok()?;
        let _ = mixer.set_loop(hum, Some((0, frames)));
        let _ = mixer.set_gain(hum, 0.32);
        let buzz_clip = buzz(rate);
        let frames = buzz_clip.len() as u64;
        let player = ClipPlayer { interp: Interp::Linear, max_voices: 1, max_starts: 4, steal: Steal::Oldest, ..ClipPlayer::new(Arc::new(Clip::from_planar(rate, &[&buzz_clip]))) };
        let buzz = mixer.add_track("buzz", Source::clip_player(player)).ok()?;
        let _ = mixer.set_loop(buzz, Some((0, frames)));
        let _ = mixer.set_gain(buzz, 0.14);
        let _ = mixer.set_gain(mixer.master(), 0.8);
        mixer.commit();
        Some(Audio { _stream: stream, _host: host, mixer, tracks, hum, humming: false, buzz, buzzing: false, muted: false, seed: 0x1234_5678 })
    }

    /// Play what the game asked for since the last frame, start or stop
    /// the hum, and follow the mute. Sends nothing when nothing changed.
    pub fn update(&mut self, game: &mut Game) {
        let mut sent = false;
        if game.muted != self.muted {
            self.muted = game.muted;
            let _ = self.mixer.set_mute(self.mixer.master(), self.muted);
            sent = true;
        }
        for (i, n) in game.sfx.iter_mut().enumerate() {
            if *n == 0 {
                continue;
            }
            // many at once play as one, a little louder; shots get a
            // slightly different pitch each, so a burst does not drone
            let gain = 1.0 + 0.2 * ((*n).min(4) - 1) as f32;
            *n = 0;
            if self.muted {
                continue;
            }
            self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let mut speed = 1.0 + ((self.seed >> 16) as f32 / 65536.0 - 0.5) * 0.08;
            if Sfx::ALL[i] == Sfx::Chain {
                // each link of a chain a step higher (a semitone)
                speed = 2f32.powf(game.chain.min(12) as f32 / 12.0);
            }
            let _ = self.mixer.play(self.tracks[i], PlayInfo { speed, gain, ..PlayInfo::now() });
            sent = true;
        }
        let hum = game.crushing && game.playing() && !self.muted;
        if hum != self.humming {
            self.humming = hum;
            let _ = if hum { self.mixer.play(self.hum, PlayInfo::now()) } else { self.mixer.stop(self.hum, None) };
            sent = true;
        }
        let buzz = game.tethered() && game.playing() && !self.muted;
        if buzz != self.buzzing {
            self.buzzing = buzz;
            let _ = if buzz { self.mixer.play(self.buzz, PlayInfo::now()) } else { self.mixer.stop(self.buzz, None) };
            sent = true;
        }
        if sent {
            self.mixer.commit();
        }
    }
}

/// The level of each sound in the mix.
fn level(s: Sfx) -> f32 {
    match s {
        Sfx::Hit => 0.25,
        Sfx::Crit => 0.35,
        Sfx::Lmg | Sfx::Carbine => 0.4,
        Sfx::Beam => 0.35,
        Sfx::Bounce | Sfx::MineBeep | Sfx::EnemyShot => 0.35,
        Sfx::Crush => 0.5,
        Sfx::CoreBlast => 0.8,
        _ => 0.6,
    }
}

// ---- the synthesizer --------------------------------------------------

/// The shape of a voice's wave.
#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Square,
    Saw,
    Tri,
    Noise,
}

/// One voice of a sound: a wave whose pitch glides from `f0` to `f1`
/// (Hz), at `gain`, starting at `at` seconds, with an attack and an
/// exponential decay (seconds to fall to about a third), and a low-pass
/// filter (0..1, 1 is open) that makes noise dull or bright.
#[derive(Clone, Copy)]
struct Voice {
    wave: Wave,
    f0: f32,
    f1: f32,
    gain: f32,
    at: f32,
    attack: f32,
    decay: f32,
    tone: f32,
}

const fn voice(wave: Wave, f0: f32, f1: f32, gain: f32, decay: f32) -> Voice {
    Voice { wave, f0, f1, gain, at: 0.0, attack: 0.002, decay, tone: 1.0 }
}

/// Add `v` into `out` at `rate` samples a second.
fn add(out: &mut [f32], rate: f32, v: Voice) {
    let start = (v.at * rate) as usize;
    let len = out.len().saturating_sub(start);
    let mut phase = 0.0f32;
    let mut low = 0.0f32;
    let mut seed = 0x9E37_79B9u32 ^ (v.f0 as u32).wrapping_mul(2_654_435_761);
    let ratio = (v.f1.max(1.0) / v.f0.max(1.0)).ln();
    for i in 0..len {
        let t = i as f32 / rate;
        let k = i as f32 / len.max(1) as f32;
        let f = v.f0.max(1.0) * (ratio * k).exp();
        phase = (phase + f / rate).fract();
        let x = match v.wave {
            Wave::Sine => (phase * std::f32::consts::TAU).sin(),
            Wave::Square => {
                if phase < 0.5 {
                    0.7
                } else {
                    -0.7
                }
            }
            Wave::Saw => (phase * 2.0 - 1.0) * 0.7,
            Wave::Tri => 1.0 - 4.0 * (phase - 0.5).abs(),
            Wave::Noise => {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
            }
        };
        low += (x - low) * v.tone;
        let env = (t / v.attack).min(1.0) * (-t / v.decay).exp();
        out[start + i] += low * env * v.gain;
    }
}

/// A sound of `seconds` from `voices`, faded out at its end and kept
/// under full scale.
fn render(seconds: f32, rate: u32, voices: &[Voice]) -> Vec<f32> {
    let r = rate as f32;
    let mut out = vec![0.0; (seconds * r) as usize];
    for v in voices {
        add(&mut out, r, *v);
    }
    let fade = (0.01 * r) as usize;
    let n = out.len();
    for i in 0..fade.min(n) {
        out[n - 1 - i] *= i as f32 / fade as f32;
    }
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.95 {
        let k = 0.95 / peak;
        out.iter_mut().for_each(|s| *s *= k);
    }
    out
}

/// A voice that starts later.
fn later(mut v: Voice, at: f32) -> Voice {
    v.at = at;
    v
}

/// A voice through a low-pass filter (smaller `tone`: duller).
fn dull(mut v: Voice, tone: f32) -> Voice {
    v.tone = tone;
    v
}

/// Make the clip of sound `s`.
pub fn make(s: Sfx, rate: u32) -> Vec<f32> {
    use Wave::*;
    match s {
        Sfx::Carbine => render(0.12, rate, &[dull(voice(Noise, 1.0, 1.0, 0.6, 0.018), 0.5), voice(Square, 240.0, 90.0, 0.35, 0.03)]),
        Sfx::Scatter => render(0.4, rate, &[dull(voice(Noise, 1.0, 1.0, 0.9, 0.08), 0.35), voice(Sine, 130.0, 42.0, 0.8, 0.09)]),
        Sfx::Ricochet => render(0.2, rate, &[voice(Tri, 950.0, 380.0, 0.5, 0.06), dull(voice(Noise, 1.0, 1.0, 0.3, 0.015), 0.6)]),
        Sfx::Lmg => render(0.1, rate, &[dull(voice(Noise, 1.0, 1.0, 0.6, 0.016), 0.4), voice(Square, 170.0, 70.0, 0.4, 0.028)]),
        Sfx::Rail => render(0.6, rate, &[voice(Saw, 2200.0, 180.0, 0.45, 0.15), voice(Sine, 70.0, 40.0, 0.8, 0.15), dull(voice(Noise, 1.0, 1.0, 0.4, 0.04), 0.7)]),
        Sfx::Beam => render(0.13, rate, &[Voice { attack: 0.01, ..voice(Saw, 110.0, 112.0, 0.45, 0.5) }, Voice { attack: 0.01, ..voice(Square, 221.0, 219.0, 0.2, 0.5) }]),
        Sfx::Swarm => render(0.3, rate, &[dull(Voice { attack: 0.03, ..voice(Noise, 1.0, 1.0, 0.5, 0.1) }, 0.25), voice(Square, 300.0, 620.0, 0.2, 0.08)]),
        Sfx::Arc => render(0.22, rate, &[dull(voice(Noise, 1.0, 1.0, 0.6, 0.05), 0.9), voice(Saw, 1500.0, 800.0, 0.3, 0.06), later(dull(voice(Noise, 1.0, 1.0, 0.4, 0.03), 0.9), 0.06)]),
        Sfx::Bounce => render(0.1, rate, &[voice(Sine, 2400.0, 1700.0, 0.5, 0.03)]),
        Sfx::Hit => render(0.06, rate, &[dull(voice(Noise, 1.0, 1.0, 0.5, 0.008), 0.6), voice(Sine, 620.0, 500.0, 0.3, 0.015)]),
        Sfx::Crit => render(0.1, rate, &[voice(Sine, 1250.0, 1250.0, 0.4, 0.03), voice(Sine, 1870.0, 1870.0, 0.3, 0.025)]),
        Sfx::Kill => render(0.3, rate, &[dull(voice(Noise, 1.0, 1.0, 0.7, 0.05), 0.4), voice(Sine, 320.0, 55.0, 0.7, 0.07)]),
        Sfx::BigKill => render(0.8, rate, &[voice(Sine, 95.0, 30.0, 1.0, 0.25), dull(voice(Noise, 1.0, 1.0, 0.8, 0.2), 0.2)]),
        Sfx::Explode => render(0.4, rate, &[dull(voice(Noise, 1.0, 1.0, 0.8, 0.1), 0.25), voice(Sine, 110.0, 38.0, 0.7, 0.1)]),
        Sfx::Reload => render(0.16, rate, &[dull(voice(Noise, 1.0, 1.0, 0.5, 0.006), 0.8), later(voice(Tri, 400.0, 300.0, 0.3, 0.02), 0.07)]),
        Sfx::Loaded => render(0.14, rate, &[dull(voice(Noise, 1.0, 1.0, 0.6, 0.008), 0.7), later(voice(Tri, 900.0, 900.0, 0.3, 0.02), 0.04)]),
        Sfx::Dry => render(0.05, rate, &[voice(Square, 1800.0, 1600.0, 0.25, 0.006)]),
        Sfx::Hurt => render(0.3, rate, &[voice(Square, 230.0, 110.0, 0.45, 0.08), dull(voice(Noise, 1.0, 1.0, 0.5, 0.05), 0.3)]),
        Sfx::ShieldOn => render(0.45, rate, &[Voice { attack: 0.05, ..voice(Sine, 180.0, 620.0, 0.6, 0.25) }, voice(Square, 90.0, 180.0, 0.2, 0.2)]),
        Sfx::ShieldOff => render(0.4, rate, &[voice(Sine, 600.0, 140.0, 0.5, 0.15)]),
        Sfx::Crush => render(0.14, rate, &[dull(voice(Noise, 1.0, 1.0, 0.8, 0.04), 0.15), voice(Square, 72.0, 55.0, 0.4, 0.05)]),
        Sfx::Pulse => render(0.6, rate, &[voice(Sine, 90.0, 40.0, 0.9, 0.2), dull(Voice { attack: 0.02, ..voice(Noise, 1.0, 1.0, 0.5, 0.15) }, 0.3)]),
        Sfx::Dash => render(0.25, rate, &[dull(Voice { attack: 0.03, ..voice(Noise, 1.0, 1.0, 0.6, 0.07) }, 0.5)]),
        Sfx::LevelUp => render(0.75, rate, &[voice(Tri, 523.0, 523.0, 0.5, 0.1), later(voice(Tri, 659.0, 659.0, 0.5, 0.1), 0.1), later(voice(Tri, 784.0, 784.0, 0.5, 0.1), 0.2), later(voice(Tri, 1047.0, 1047.0, 0.6, 0.2), 0.3)]),
        Sfx::Unlock => render(1.0, rate, &[
            voice(Square, 392.0, 392.0, 0.3, 0.1),
            later(voice(Square, 523.0, 523.0, 0.3, 0.1), 0.1),
            later(voice(Square, 659.0, 659.0, 0.3, 0.1), 0.2),
            later(voice(Square, 784.0, 784.0, 0.35, 0.3), 0.3),
            later(voice(Sine, 1568.0, 1568.0, 0.25, 0.3), 0.3),
            later(voice(Sine, 2093.0, 2093.0, 0.2, 0.25), 0.42),
        ]),
        Sfx::Pickup => render(0.16, rate, &[voice(Sine, 880.0, 1320.0, 0.5, 0.05)]),
        Sfx::Wave => render(0.7, rate, &[dull(Voice { attack: 0.02, ..voice(Saw, 220.0, 220.0, 0.4, 0.15) }, 0.2), later(dull(Voice { attack: 0.02, ..voice(Saw, 330.0, 330.0, 0.4, 0.2) }, 0.2), 0.2)]),
        Sfx::EnemyShot => render(0.16, rate, &[voice(Sine, 520.0, 240.0, 0.4, 0.05)]),
        Sfx::Charge => render(0.35, rate, &[Voice { attack: 0.05, ..voice(Saw, 110.0, 420.0, 0.5, 0.15) }, dull(voice(Noise, 1.0, 1.0, 0.3, 0.1), 0.3)]),
        Sfx::Switch => render(0.08, rate, &[dull(voice(Noise, 1.0, 1.0, 0.4, 0.005), 0.8), voice(Tri, 640.0, 640.0, 0.3, 0.015)]),
        Sfx::Rocket => render(0.5, rate, &[dull(Voice { attack: 0.01, ..voice(Noise, 1.0, 1.0, 0.8, 0.15) }, 0.2), voice(Saw, 80.0, 160.0, 0.3, 0.12)]),
        Sfx::RocketBlast => render(0.6, rate, &[dull(voice(Noise, 1.0, 1.0, 1.0, 0.14), 0.18), voice(Sine, 85.0, 30.0, 0.9, 0.16)]),
        Sfx::MineDrop => render(0.2, rate, &[voice(Sine, 160.0, 120.0, 0.5, 0.04), later(dull(voice(Noise, 1.0, 1.0, 0.4, 0.01), 0.6), 0.03)]),
        Sfx::MineBeep => render(0.08, rate, &[voice(Square, 1760.0, 1760.0, 0.25, 0.03)]),
        Sfx::CoreBlast => render(1.0, rate, &[voice(Sine, 60.0, 24.0, 1.0, 0.3), dull(voice(Noise, 1.0, 1.0, 0.9, 0.25), 0.1), voice(Saw, 240.0, 60.0, 0.25, 0.15)]),
        Sfx::Chain => render(0.25, rate, &[voice(Tri, 660.0, 990.0, 0.5, 0.08), later(voice(Sine, 1320.0, 1320.0, 0.25, 0.06), 0.06)]),
        Sfx::Fuse => render(0.5, rate, &[voice(Square, 300.0, 1200.0, 0.3, 0.2), dull(Voice { attack: 0.05, ..voice(Noise, 1.0, 1.0, 0.3, 0.2) }, 0.7)]),
        Sfx::Zap => render(0.25, rate, &[dull(voice(Noise, 1.0, 1.0, 0.8, 0.04), 0.95), voice(Square, 1800.0, 600.0, 0.35, 0.05), later(dull(voice(Noise, 1.0, 1.0, 0.5, 0.03), 0.95), 0.07)]),
        Sfx::MineBlast => render(0.9, rate, &[dull(voice(Noise, 1.0, 1.0, 1.0, 0.22), 0.12), voice(Sine, 70.0, 26.0, 1.0, 0.25), voice(Square, 140.0, 50.0, 0.2, 0.1)]),
    }
}

/// The crush shield's hum: one second that loops without a seam (every
/// part has a whole number of cycles in it).
fn hum(rate: u32) -> Vec<f32> {
    let r = rate as f32;
    (0..rate)
        .map(|i| {
            let t = i as f32 / r;
            let tau = std::f32::consts::TAU;
            let wobble = 0.75 + 0.25 * (tau * 6.0 * t).sin();
            ((tau * 55.0 * t).sin() * 0.5 + (tau * 110.0 * t).sin() * 0.25 + (tau * 165.0 * t).sin() * 0.12) * wobble
        })
        .collect()
}

/// The tethers' buzz: one second of a thin electric hum that loops
/// without a seam (whole cycles), with a flutter.
fn buzz(rate: u32) -> Vec<f32> {
    (0..rate).map(|i| buzz_at(i as f32 / rate as f32)).collect()
}

/// The buzz at `t` seconds.
fn buzz_at(t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let saw = |f: f32| ((t * f).fract() * 2.0 - 1.0) * 0.5;
    (saw(120.0) * 0.5 + saw(240.0) * 0.3 + (tau * 360.0 * t).sin() * 0.2) * (0.7 + 0.3 * (tau * 15.0 * t).sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sound is made, short, not silent and under full scale.
    #[test]
    fn every_sound_is_made() {
        for s in Sfx::ALL {
            let clip = make(s, 48_000);
            let peak = clip.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(!clip.is_empty() && clip.len() <= 48_000, "{s:?}: {} samples", clip.len());
            assert!(peak > 0.05 && peak <= 0.96, "{s:?}: peak {peak}");
            assert!(clip.iter().all(|x| x.is_finite()));
            assert!(clip.last().unwrap().abs() < 1e-3, "{s:?} ends at silence");
        }
        for (i, s) in Sfx::ALL.iter().enumerate() {
            assert_eq!(*s as usize, i, "Sfx::ALL is in order");
        }
    }

    /// The hum loops without a click: its end meets its start.
    #[test]
    fn the_hum_loops_without_a_seam() {
        assert!(buzz(48_000).len() == 48_000 && (buzz_at(0.0) - buzz_at(1.0)).abs() < 0.01, "the buzz: one second starts as it ends");
        let h = hum(48_000);
        let (first, last) = (h[0], h[h.len() - 1]);
        assert!((first - last).abs() < 0.02, "{first} {last}");
    }

    /// A made sound plays through a mixer run by hand (no device).
    #[test]
    fn a_sound_plays_through_the_mixer() {
        let (mut mixer, mut processor) = Mixer::new(MixerConfig { sample_rate: 48_000, max_frames: 256, ..MixerConfig::default() });
        let clip = Arc::new(Clip::from_planar(48_000, &[&make(Sfx::Carbine, 48_000)]));
        let t = mixer.add_track("carbine", Source::clip_player(ClipPlayer::new(clip))).unwrap();
        mixer.commit();
        mixer.play(t, PlayInfo::now()).unwrap();
        mixer.commit();
        let mut out = vec![0.0f32; 512];
        processor.render(&mut out, 2);
        assert!(out.iter().any(|s| s.abs() > 0.01), "the shot is heard");
    }
}
