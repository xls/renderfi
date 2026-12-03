//! Clip player voices: every start plays on a voice of its own, voices
//! mix, a full player steals or skips and says so in `EngineStats`.
//! Headless: the processor runs by hand, no device.

use rf_audio::*;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn cfg() -> MixerConfig {
    MixerConfig { sample_rate: RATE, max_frames: 128, smoothing_ms: 0.0, input_channels: 0, ..MixerConfig::default() }
}

/// Runs the processor for `frames` frames, stereo, in blocks of `block`;
/// gives the left side.
fn run(p: &mut Processor, frames: usize, block: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    for chunk in out.chunks_mut(block * 2) {
        p.render(chunk, 2);
    }
    out.chunks(2).map(|f| f[0]).collect()
}

/// A mono clip of `frames` frames, all `v`.
fn flat(frames: usize, v: f32) -> Arc<Clip> {
    Arc::new(Clip::from_planar(RATE, &[&vec![v; frames]]))
}

/// A mono clip whose frame `i` is `i / 1024`.
fn ramp(frames: usize) -> Arc<Clip> {
    let s: Vec<f32> = (0..frames).map(|i| i as f32 / 1024.0).collect();
    Arc::new(Clip::from_planar(RATE, &[&s]))
}

/// A track that plays `player` on the master, with the balance law (a
/// mono clip comes out at its own level on the left).
fn track(m: &mut Mixer, player: ClipPlayer) -> ChannelId {
    let t = m.add_track("clip", Source::clip_player(player)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.commit();
    t
}

fn linear(clip: Arc<Clip>) -> ClipPlayer {
    ClipPlayer { interp: Interp::Linear, ..ClipPlayer::new(clip) }
}

/// The port's probe (gap 530): two starts sent before the first plays.
#[test]
fn two_waiting_starts_on_one_player_both_play() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("tap", Source::clip(flat(480, 0.5), Interp::Linear)).unwrap();
    m.play(t, PlayInfo::at(1000)).unwrap();
    m.play(t, PlayInfo::at(3000)).unwrap();
    m.commit();
    let out = run(&mut p, 4800, 128);
    let heard = |from: usize| out[from..from + 480].iter().all(|s| s.abs() > 1e-3);
    assert!(heard(1000), "the first start was lost");
    assert!(heard(3000), "the second start was lost");
    assert!(out[1480..3000].iter().all(|s| *s == 0.0));
}

/// The port's lock-in: twelve taps 80 ms apart and a latch 40 ms after the
/// last, all sent at the press. Every one is heard once, at its frame.
#[test]
fn twelve_taps_sent_at_once_all_play_at_their_frames() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, linear(flat(480, 0.5)));
    let gap = RATE as u64 * 80 / 1000;
    let mut at: Vec<u64> = (0..12).map(|i| 1000 + i * gap).collect();
    at.push(at[11] + gap / 2);
    for &f in &at {
        m.play(t, PlayInfo::at(f)).unwrap();
    }
    m.commit();
    let total = (at[12] + 2000) as usize;
    let out = run(&mut p, total, 128);
    for (i, &f) in at.iter().enumerate() {
        let f = f as usize;
        assert!(out[f..f + 480].iter().all(|s| (s - 0.5).abs() < 1e-6), "tap {i} at frame {f}");
        assert_eq!(out[f - 1], 0.0, "tap {i} starts on its frame");
        assert_eq!(out[f + 480], 0.0, "tap {i} plays once");
    }
    let heard = out.iter().filter(|s| **s != 0.0).count();
    assert_eq!(heard, 13 * 480);
    let s = m.stats();
    assert_eq!((s.starts_stolen, s.starts_skipped, s.starts_dropped), (0, 0, 0));
    assert_eq!(s.peak_voices, 1, "the taps do not overlap");
    assert_eq!(s.voices, 0, "all ended");
}

/// Twelve starts on the same frame: twelve voices mix.
#[test]
fn twelve_starts_on_one_frame_mix() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, linear(flat(1000, 0.05)));
    for _ in 0..12 {
        m.play(t, PlayInfo::at(200)).unwrap();
    }
    m.commit();
    let out = run(&mut p, 512, 128);
    assert!(out[..200].iter().all(|s| *s == 0.0));
    for (i, s) in out[200..].iter().enumerate() {
        assert!((s - 0.6).abs() < 1e-5, "frame {}: {s}", 200 + i);
    }
    let energy: f32 = out.iter().map(|s| s * s).sum();
    assert!((energy - 312.0 * 0.36).abs() < 1e-2, "{energy}");
    let s = m.stats();
    assert_eq!((s.voices, s.peak_voices), (12, 12));
    m.reset_worst();
    run(&mut p, 1000, 128);
    let s = m.stats();
    assert_eq!((s.voices, s.peak_voices), (0, 12), "the peak of the last callbacks that played");
}

/// A full player steals the voice that started first, at the new start's
/// frame, and counts it.
#[test]
fn a_full_player_steals_the_oldest_voice() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, ClipPlayer { max_voices: 2, ..linear(ramp(1000)) });
    for at in [0, 100, 200] {
        m.play(t, PlayInfo::at(at)).unwrap();
    }
    m.commit();
    let out = run(&mut p, 300, 64);
    let v = |i: u32| i as f32 / 1024.0;
    assert_eq!(out[50], v(50));
    assert_eq!(out[150], v(150) + v(50));
    // the voice of frame 0 stopped at frame 200: the voices of 100 and 200
    assert_eq!(out[199], v(199) + v(99));
    assert_eq!(out[250], v(150) + v(50));
    let s = m.stats();
    assert_eq!((s.starts_stolen, s.starts_skipped, s.starts_dropped), (1, 0, 0));
    assert_eq!(s.voices, 2);
}

/// A voice that ends on the frame of a new start is not stolen.
#[test]
fn a_voice_that_ended_is_free_before_any_steal() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, ClipPlayer { max_voices: 1, ..linear(flat(50, 0.5)) });
    m.play(t, PlayInfo::at(10)).unwrap();
    m.play(t, PlayInfo::at(100)).unwrap();
    m.commit();
    let out = run(&mut p, 256, 128);
    assert_eq!(out.iter().filter(|s| **s != 0.0).count(), 100);
    assert_eq!(m.stats().starts_stolen, 0);
}

/// One voice: a new start plays the clip from its start again (a player
/// that restarts), and the old one is counted as stolen.
#[test]
fn one_voice_restarts_the_clip() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, ClipPlayer { max_voices: 1, ..linear(ramp(1000)) });
    m.play(t, PlayInfo::at(0)).unwrap();
    m.play(t, PlayInfo::at(50)).unwrap();
    m.commit();
    let out = run(&mut p, 128, 128);
    assert_eq!(out[49], 49.0 / 1024.0);
    assert_eq!(out[60], 10.0 / 1024.0);
    assert_eq!(m.stats().starts_stolen, 1);
}

/// `Steal::Skip`: the sounds that play go on; the new start is not played.
#[test]
fn skip_keeps_the_voices_that_play() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, ClipPlayer { max_voices: 2, steal: Steal::Skip, ..linear(ramp(1000)) });
    for at in [0, 100, 200] {
        m.play(t, PlayInfo::at(at)).unwrap();
    }
    m.commit();
    let out = run(&mut p, 300, 64);
    assert_eq!(out[250], (250.0 + 150.0) / 1024.0);
    let s = m.stats();
    assert_eq!((s.starts_stolen, s.starts_skipped, s.starts_dropped), (0, 1, 0));
}

/// A full queue of waiting starts drops the new start and counts it.
#[test]
fn a_full_queue_drops_the_new_start() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, ClipPlayer { max_starts: 2, ..linear(flat(10, 0.5)) });
    for at in [100, 200, 300] {
        m.play(t, PlayInfo::at(at)).unwrap();
    }
    m.commit();
    let out = run(&mut p, 400, 128);
    assert!(out[100..110].iter().all(|s| *s == 0.5));
    assert!(out[200..210].iter().all(|s| *s == 0.5));
    assert!(out[300..310].iter().all(|s| *s == 0.0), "the third start was dropped");
    assert_eq!(m.stats().starts_dropped, 1);
}

/// Stop: voices and earlier starts stop at its frame; later starts are
/// cancelled. A start after the stop plays again.
#[test]
fn stop_ends_voices_and_cancels_later_starts() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, linear(flat(1000, 0.25)));
    m.play(t, PlayInfo::at(0)).unwrap();
    m.play(t, PlayInfo::at(50)).unwrap();
    m.play(t, PlayInfo::at(200)).unwrap();
    m.stop(t, Some(100)).unwrap();
    m.commit();
    let out = run(&mut p, 256, 64);
    assert_eq!(out[10], 0.25);
    assert_eq!(out[60], 0.5);
    assert_eq!(out[99], 0.5);
    assert!(out[100..].iter().all(|s| *s == 0.0), "stopped at 100, the start at 200 cancelled");
    m.play(t, PlayInfo::now()).unwrap();
    m.commit();
    let out = run(&mut p, 64, 64);
    assert!(out.iter().all(|s| *s == 0.25), "a new start after the stop plays");
}

/// Waiting starts and playing voices go on across a change of the graph.
#[test]
fn voices_survive_a_new_graph() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, linear(flat(1000, 0.25)));
    m.play(t, PlayInfo::at(0)).unwrap();
    m.play(t, PlayInfo::at(300)).unwrap();
    m.commit();
    run(&mut p, 128, 128);
    m.add_track("other", Source::silence()).unwrap();
    m.commit();
    let out = run(&mut p, 384, 128);
    assert_eq!(out[0], 0.25, "the voice of frame 0 plays on");
    assert_eq!(out[300 - 128], 0.5, "the start of frame 300 waited");
}

/// `instant_of`: none before the first callback, then the engine frames
/// on the app's clock at the engine's rate, plus the output latency.
#[test]
fn instant_of_maps_engine_frames_to_the_clock() {
    let (m, mut p) = Mixer::new(MixerConfig { output_latency_frames: 4800, ..cfg() });
    assert_eq!(m.instant_of(0), None);
    let before = rf_util::time::Instant::now();
    run(&mut p, 128, 128);
    let after = rf_util::time::Instant::now();
    let a = m.instant_of(128).unwrap();
    let b = m.instant_of(128 + RATE as u64).unwrap();
    assert_eq!(b.duration_since(a), std::time::Duration::from_secs(1));
    // frame 0 ran in the callback, between `before` and `after`; it is
    // heard 100 ms (4800 frames) later
    let zero = m.instant_of(0).unwrap();
    let ms100 = std::time::Duration::from_millis(100);
    assert!(zero >= before + ms100 && zero <= after + ms100);
}

/// The port's probe (gap 541): each voice keeps its own level. A cue at
/// level 1 and a second at level 0.25 while the first still rings: at
/// frame 1600 both are heard as asked, 0.5 + 0.125 (times the pan law's
/// 0.707 in the middle), as on the web.
#[test]
fn a_voice_keeps_its_own_level_when_another_starts() {
    let clip = Arc::new(Clip::from_interleaved(RATE, 1, &[0.5f32; 2000]));
    let cfg = MixerConfig { input_channels: 0, sample_rate: RATE, smoothing_ms: 0.0, ..Default::default() };
    let (mut m, mut p) = Mixer::new(cfg);
    let t = m.add_track("tap", Source::clip(clip, Interp::Linear)).unwrap();
    m.commit();
    m.play(t, PlayInfo::at(1000)).unwrap();
    m.play(t, PlayInfo { gain: 0.25, ..PlayInfo::at(1500) }).unwrap();
    m.commit();
    let out = run(&mut p, 4800, 512);
    let first_alone = out[1200];
    assert!((first_alone - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{first_alone}");
    assert!((out[1600] - 0.442).abs() < 1e-3, "{} at frame 1600, the web gives 0.442", out[1600]);
    assert!((out[1600] - first_alone * 1.25).abs() < 1e-5);
}

/// Each voice keeps its own speed: a cue a step higher does not bend the
/// one before it. Speeds and gains multiply with the track's.
#[test]
fn a_voice_keeps_its_own_speed_times_the_tracks() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = track(&mut m, linear(ramp(4000)));
    m.play(t, PlayInfo::at(0)).unwrap();
    m.play(t, PlayInfo { speed: 2.0, gain: 0.5, ..PlayInfo::at(100) }).unwrap();
    m.commit();
    let out = run(&mut p, 200, 64);
    let v = |x: f32| x / 1024.0;
    assert_eq!(out[150], v(150.0) + 0.5 * v(100.0), "the first at its speed, the second twice as fast at half the level");
    // the track's speed and gain multiply every voice's
    m.set(t, Param::Speed, 0.5).unwrap();
    m.set_gain(t, 2.0).unwrap();
    m.commit();
    let out = run(&mut p, 10, 10);
    assert_eq!(out[0], 2.0 * (v(200.0) + 0.5 * v(200.0)));
    assert_eq!(out[2], 2.0 * (v(201.0) + 0.5 * v(202.0)));
    assert_eq!(m.play(t, PlayInfo { gain: f32::NAN, ..PlayInfo::now() }), Err(MixError::WrongKind));
}
