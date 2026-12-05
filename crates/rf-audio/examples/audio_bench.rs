//! CPU time of the mixer per callback: 64 and 256 tracks at 48 kHz with
//! 128-frame buffers, in three scenes, plus the mixing kernels per SIMD
//! level. No device, no sound: the processor runs straight on this thread.
//!
//!   cargo run --release -p rf-audio --example audio_bench
//!   cargo run --release -p rf-audio --example audio_bench -- --quick
//!
//! Scenes:
//! - tones: a sine per track, panned, into the master;
//! - clips: a stereo clip per track at a varispeed of 0.93 (cubic), looping,
//!   two post-fader sends to four buses;
//! - busy:  clips with sinc interpolation, gain and pan ramps that never
//!   stop (one value per sample), sends, eight group buses.

use rf_audio::dsp::simd::{self, Level};
use rf_audio::*;
use std::sync::Arc;
use rf_util::time::Instant;

const RATE: u32 = 48_000;
const FRAMES: usize = 128;

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Tones,
    Clips,
    Busy,
}

fn clip() -> Arc<Clip> {
    let mut x = 1u32;
    let n = RATE as usize * 2;
    let mut l = vec![0.0f32; n];
    let mut r = vec![0.0f32; n];
    for i in 0..n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let noise = (x as i32) as f32 / 2_147_483_648.0;
        l[i] = 0.3 * (i as f32 * 0.01).sin() + 0.05 * noise;
        r[i] = 0.3 * (i as f32 * 0.013).sin() - 0.05 * noise;
    }
    Arc::new(Clip::from_planar(44_100, &[&l, &r]))
}

fn build(tracks: usize, scene: Scene, level: Option<Level>) -> (Mixer, Processor, Vec<ChannelId>) {
    let (mut m, p) = Mixer::new(MixerConfig { sample_rate: RATE, max_frames: FRAMES as u32, max_nodes: 4096, simd: level, ..MixerConfig::default() });
    let c = clip();
    let buses: Vec<ChannelId> = (0..4).map(|i| m.add_bus(&format!("fx{i}")).unwrap()).collect();
    let groups: Vec<ChannelId> = (0..8).map(|i| m.add_bus(&format!("group{i}")).unwrap()).collect();
    let mut ids = Vec::new();
    for i in 0..tracks {
        let src = match scene {
            Scene::Tones => Source::tone(Wave::Sine, 100.0 + i as f32, 0.01),
            Scene::Clips => Source::clip(c.clone(), Interp::Cubic),
            Scene::Busy => Source::clip(c.clone(), Interp::Sinc),
        };
        let t = m.add_track(&format!("t{i}"), src).unwrap();
        m.set_pan(t, (i % 17) as f32 / 8.0 - 1.0).unwrap();
        if scene != Scene::Tones {
            m.set_loop(t, Some((0, u64::MAX))).unwrap();
            m.set(t, Param::Speed, 0.93).unwrap();
            m.add_send(t, buses[i % 4], 0.2, SendPoint::PostFader).unwrap();
            m.add_send(t, buses[(i + 1) % 4], 0.1, SendPoint::PostFader).unwrap();
        }
        if scene == Scene::Busy {
            m.set_output(t, groups[i % 8]).unwrap();
        }
        ids.push(t);
    }
    m.commit();
    for &t in &ids {
        m.play(t, PlayInfo::now()).unwrap();
    }
    m.commit();
    (m, p, ids)
}

/// Keeps a ramp going on every track (busy scene).
fn keep_moving(m: &mut Mixer, ids: &[ChannelId], round: u64) {
    let now = m.position();
    for (i, &t) in ids.iter().enumerate() {
        let v = if (round + i as u64).is_multiple_of(2) { 0.2 } else { 0.8 };
        m.schedule(t, Param::Gain, ParamEvent::Ramp { start: now, end: now + 4 * FRAMES as u64, value: v, curve: Curve::Exponential }).unwrap();
        m.schedule(t, Param::Pan, ParamEvent::Ramp { start: now, end: now + 4 * FRAMES as u64, value: v * 2.0 - 1.0, curve: Curve::Linear }).unwrap();
    }
    m.commit();
}

struct Result {
    mean_us: f64,
    p99_us: f64,
    max_us: f64,
}

fn measure(tracks: usize, scene: Scene, level: Option<Level>, callbacks: usize) -> Result {
    let (mut m, mut p, ids) = build(tracks, scene, level);
    let mut out = vec![0.0f32; FRAMES * 2];
    for i in 0..500 {
        if scene == Scene::Busy && i % 4 == 0 {
            keep_moving(&mut m, &ids, i as u64);
        }
        p.render(&mut out, 2);
    }
    let mut times = Vec::with_capacity(callbacks);
    for i in 0..callbacks {
        if scene == Scene::Busy && i % 4 == 0 {
            keep_moving(&mut m, &ids, i as u64);
        }
        let t = Instant::now();
        p.render(&mut out, 2);
        times.push(t.elapsed().as_nanos() as f64 / 1000.0);
        std::hint::black_box(&out);
        if i % 64 == 0 {
            m.commit();
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    Result { mean_us: mean, p99_us: times[times.len() * 99 / 100], max_us: *times.last().unwrap() }
}

fn kernels(quick: bool) {
    println!("\nKernels: ns per 128 samples (one channel of one block)");
    let a = vec![0.25f32; FRAMES];
    let g = vec![0.5f32; FRAMES];
    let mut d = vec![0.0f32; FRAMES];
    let reps = if quick { 200_000 } else { 2_000_000 };
    for level in simd::levels() {
        let k = simd::kernels_for(level).unwrap();
        let mut row = format!("  {:<7}", format!("{level:?}"));
        let time = |f: &dyn Fn(&mut [f32]), d: &mut Vec<f32>| {
            let t = Instant::now();
            for _ in 0..reps {
                f(std::hint::black_box(d.as_mut_slice()));
            }
            t.elapsed().as_nanos() as f64 / reps as f64
        };
        row += &format!("  add {:5.1}", time(&|d| (k.add)(d, &a), &mut d));
        row += &format!("  add_scaled {:5.1}", time(&|d| (k.add_scaled)(d, &a, 0.7), &mut d));
        row += &format!("  add_mul {:5.1}", time(&|d| (k.add_mul)(d, &a, &g), &mut d));
        row += &format!("  peak {:5.1}", time(&|d| {
            std::hint::black_box((k.peak)(d));
        }, &mut d));
        println!("{row}");
    }
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    let callbacks = if quick { 2_000 } else { 20_000 };
    let budget = FRAMES as f64 / RATE as f64 * 1e6;
    println!("rf-audio mixer, {RATE} Hz, {FRAMES} frames per callback (budget {budget:.0} us), SIMD {:?}", simd::kernels().level);
    println!("{:<8} {:>6} {:>10} {:>10} {:>10} {:>9}", "scene", "tracks", "mean us", "p99 us", "worst us", "of budget");
    for scene in [Scene::Tones, Scene::Clips, Scene::Busy] {
        for tracks in [64usize, 256] {
            let r = measure(tracks, scene, None, callbacks);
            let name = match scene {
                Scene::Tones => "tones",
                Scene::Clips => "clips",
                Scene::Busy => "busy",
            };
            println!("{name:<8} {tracks:>6} {:>10.1} {:>10.1} {:>10.1} {:>8.1}%", r.mean_us, r.p99_us, r.max_us, r.mean_us / budget * 100.0);
        }
    }
    println!("\nThe clips scene, 256 tracks, per SIMD level (mean us)");
    for level in simd::levels() {
        let r = measure(256, Scene::Clips, Some(level), callbacks / 4);
        println!("  {:<7} {:8.1}", format!("{level:?}"), r.mean_us);
    }
    kernels(quick);
}
