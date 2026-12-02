//! The mixer on the null host's test clock: exact results, no device.

use rf_audio::dsp::simd::{Level, levels};
use rf_audio::dsp::tone::{Osc, phase_inc};
use rf_audio::*;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn cfg() -> MixerConfig {
    MixerConfig { sample_rate: RATE, max_frames: 128, smoothing_ms: 0.0, ..MixerConfig::default() }
}

/// Runs the processor for `frames` frames, stereo, in blocks of `block`.
fn run(p: &mut Processor, frames: usize, block: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    for chunk in out.chunks_mut(block * 2) {
        p.render(chunk, 2);
    }
    out
}

fn left(v: &[f32]) -> Vec<f32> {
    v.chunks(2).map(|f| f[0]).collect()
}

fn right(v: &[f32]) -> Vec<f32> {
    v.chunks(2).map(|f| f[1]).collect()
}

fn tone_ref(freq: f32, n: usize) -> Vec<f32> {
    let mut o = Osc::default();
    let inc = phase_inc(freq, RATE);
    (0..n).map(|_| o.next(Wave::Sine, inc)).collect()
}

#[test]
fn a_tone_track_reaches_the_master_with_its_pan_law() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("tone", Source::tone(Wave::Sine, 1000.0, 0.5)).unwrap();
    m.commit();
    let out = run(&mut p, 1000, 128);
    let want = tone_ref(1000.0, 1000);
    let (gl, gr) = PanLaw::ConstantPower.gains(0.0);
    for (i, w) in want.iter().enumerate() {
        assert_eq!(out[2 * i], w * 0.5 * gl, "left at {i}");
        assert_eq!(out[2 * i + 1], w * 0.5 * gr, "right at {i}");
    }
    // hard left: nothing on the right
    m.set_pan(t, -1.0).unwrap();
    m.commit();
    let out = run(&mut p, 256, 128);
    assert!(right(&out).iter().all(|x| x.abs() < 1e-7));
    assert_eq!(m.stats().position, 1256);
}

#[test]
fn block_size_does_not_change_the_result() {
    let make = || {
        let (mut m, p) = Mixer::new(MixerConfig { smoothing_ms: 5.0, ..cfg() });
        let t = m.add_track("a", Source::tone(Wave::Saw, 220.0, 0.8)).unwrap();
        m.add_track("b", Source::tone(Wave::Square, 330.0, 0.3)).unwrap();
        m.commit();
        m.schedule(t, Param::Gain, ParamEvent::Ramp { start: 100, end: 900, value: 0.1, curve: Curve::Exponential }).unwrap();
        m.schedule(t, Param::Pan, ParamEvent::Ramp { start: 300, end: 700, value: 0.8, curve: Curve::SCurve }).unwrap();
        m.commit();
        (m, p)
    };
    let (_m1, mut p1) = make();
    let (_m2, mut p2) = make();
    let a = run(&mut p1, 1200, 128);
    // odd blocks, cut inside ramps
    let mut b = Vec::new();
    for n in [1usize, 37, 64, 3, 128, 500, 467] {
        let mut out = vec![0.0f32; n * 2];
        p2.render(&mut out, 2);
        b.extend(out);
    }
    assert_eq!(a.len(), b.len());
    assert!(a == b, "the same graph in other blocks gave other samples");
}

#[test]
fn every_simd_level_gives_the_same_mix() {
    let mut results = Vec::new();
    for level in levels() {
        let (mut m, mut p) = Mixer::new(MixerConfig { simd: Some(level), smoothing_ms: 3.0, ..cfg() });
        let bus = m.add_bus("verb").unwrap();
        for i in 0..8 {
            let t = m.add_track(&format!("t{i}"), Source::tone(Wave::Sine, 100.0 * (i + 1) as f32, 0.2)).unwrap();
            m.set_pan(t, i as f32 / 4.0 - 1.0).unwrap();
            m.add_send(t, bus, 0.3, SendPoint::PostFader).unwrap();
        }
        m.commit();
        let tracks = m.tracks();
        m.set_gain(tracks[3], 0.25).unwrap();
        m.commit();
        assert_eq!(p.simd_level(), level);
        let out = run(&mut p, 3000, 128);
        results.push((level, out.iter().map(|x| x.to_bits()).collect::<Vec<u32>>()));
    }
    for (level, r) in &results[1..] {
        assert!(*r == results[0].1, "{level:?} differs from {:?}", results[0].0);
    }
    assert!(results.iter().any(|(l, _)| *l == Level::Scalar));
}

#[test]
fn smoothing_makes_a_ramp_not_a_jump() {
    let (mut m, mut p) = Mixer::new(MixerConfig { smoothing_ms: 1.0, ..cfg() }); // 48 frames
    let t = m.add_track("dc", Source::tone(Wave::Sine, 0.0, 1.0)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.set_source(t, Source::input(0, false)).unwrap();
    m.commit();
    let mut feed = m.input_feed().unwrap();
    feed.push(&[1.0; 2 * 400]);
    run(&mut p, 100, 100);
    m.set_gain(t, 0.0).unwrap();
    m.commit();
    let out = left(&run(&mut p, 100, 100));
    assert_eq!(out[0], 1.0);
    assert!((out[24] - 0.5).abs() < 1e-6, "{}", out[24]);
    assert!(out[48..].iter().all(|x| *x == 0.0));
}

#[test]
fn timed_events_land_on_their_sample() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("in", Source::input(0, false)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.commit();
    let mut feed = m.input_feed().unwrap();
    feed.push(&[0.5; 2 * 2048]);
    m.schedule(t, Param::Gain, ParamEvent::Set { time: 1000, value: 0.0 }).unwrap();
    m.commit();
    let out = left(&run(&mut p, 2048, 128));
    assert!(out[..1000].iter().all(|x| *x == 0.5));
    assert!(out[1000..].iter().all(|x| *x == 0.0));
}

#[test]
fn mute_and_solo() {
    let (mut m, mut p) = Mixer::new(cfg());
    let a = m.add_track("a", Source::tone(Wave::Sine, 500.0, 1.0)).unwrap();
    let b = m.add_track("b", Source::tone(Wave::Sine, 700.0, 1.0)).unwrap();
    m.commit();
    run(&mut p, 256, 128);
    let (ma, mb) = (m.meter(a), m.meter(b));
    assert!(ma.peak[0] > 0.5 && mb.peak[0] > 0.5);
    m.set_solo(a, true).unwrap();
    m.commit();
    run(&mut p, 256, 128);
    let (ma, mb) = (m.meter(a), m.meter(b));
    assert!(ma.peak[0] > 0.5, "{ma:?}");
    assert_eq!(mb.peak, [0.0, 0.0]);
    // a muted soloed track is silent too; then no solo: b plays again
    m.set_mute(a, true).unwrap();
    m.commit();
    run(&mut p, 256, 128);
    assert_eq!(m.meter(a).peak, [0.0, 0.0]);
    m.set_solo(a, false).unwrap();
    m.commit();
    run(&mut p, 256, 128);
    assert!(m.meter(b).peak[0] > 0.5);
    assert_eq!(m.mute_solo(a), Some((true, false)));
}

#[test]
fn sends_buses_and_cycles() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("in", Source::input(0, false)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    let group = m.add_bus("group").unwrap();
    let ret = m.add_bus("return").unwrap();
    m.set_output(t, group).unwrap();
    let s = m.add_send(t, ret, 0.5, SendPoint::PostFader).unwrap();
    let pre = m.add_send(t, ret, 0.25, SendPoint::PreFader).unwrap();
    m.commit();
    let mut feed = m.input_feed().unwrap();
    feed.push(&[0.5; 2 * 4096]);
    m.set_gain(t, 0.5).unwrap();
    m.commit();
    let out = left(&run(&mut p, 128, 128));
    // direct 0.5*0.5, post send 0.25*0.5, pre send 0.5*0.25
    assert_eq!(out[10], 0.25 + 0.125 + 0.125);
    assert_eq!(m.meter(group).peak[0], 0.25);
    assert_eq!(m.meter(ret).peak[0], 0.25);
    // loops are refused
    assert_eq!(m.set_output(group, ret), Ok(()));
    assert_eq!(m.add_send(ret, group, 1.0, SendPoint::PostFader), Err(MixError::Cycle));
    assert_eq!(m.set_output(ret, group), Err(MixError::Cycle));
    assert_eq!(m.add_send(t, t, 1.0, SendPoint::PostFader), Err(MixError::WrongKind));
    // group -> return -> master still sums the same
    m.commit();
    let out = left(&run(&mut p, 128, 128));
    assert_eq!(out[10], 0.5);
    // removing a send and the return bus
    m.remove(s).unwrap();
    m.remove(pre).unwrap();
    m.remove(ret).unwrap();
    m.commit();
    let out = left(&run(&mut p, 128, 128));
    assert_eq!(out[10], 0.25);
    assert_eq!(m.remove(ret), Err(MixError::NoNode));
    assert_eq!(m.remove(ChannelId::MASTER), Err(MixError::WrongKind));
}

#[test]
fn a_new_graph_keeps_the_running_state() {
    let (mut m, mut p) = Mixer::new(cfg());
    m.add_track("a", Source::tone(Wave::Sine, 440.0, 1.0)).unwrap();
    m.commit();
    let mut got = left(&run(&mut p, 1000, 100));
    // add and remove other tracks while it plays: its phase goes on
    let b = m.add_track("b", Source::silence()).unwrap();
    m.commit();
    got.extend(left(&run(&mut p, 1000, 100)));
    m.remove(b).unwrap();
    m.add_bus("bus").unwrap();
    m.commit();
    got.extend(left(&run(&mut p, 1000, 100)));
    let g = PanLaw::ConstantPower.gains(0.0).0;
    let want: Vec<f32> = tone_ref(440.0, 3000).iter().map(|x| x * g).collect();
    assert_eq!(got, want);
}

fn ramp_clip(frames: usize) -> Arc<Clip> {
    let s: Vec<f32> = (0..frames).map(|i| i as f32 / 1024.0).collect();
    Arc::new(Clip::from_planar(RATE, &[&s]))
}

#[test]
fn the_clip_player_starts_on_its_sample_loops_and_stops() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("clip", Source::clip(ramp_clip(100), Interp::Linear)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.commit();
    m.play(t, PlayInfo { at: Some(50), from: 10, ..PlayInfo::default() }).unwrap();
    m.commit();
    let out = left(&run(&mut p, 300, 64));
    assert!(out[..50].iter().all(|x| *x == 0.0));
    for i in 0..90 {
        assert_eq!(out[50 + i], (10 + i) as f32 / 1024.0, "frame {i}");
    }
    // it ran off the end: silence after
    assert!(out[140..].iter().all(|x| *x == 0.0));
    // a loop of frames 20..30, stopped at a set frame
    m.set_loop(t, Some((20, 30))).unwrap();
    m.commit();
    let now = m.position();
    m.play(t, PlayInfo { at: None, from: 25, ..PlayInfo::default() }).unwrap();
    m.stop(t, Some(now + 40)).unwrap();
    m.commit();
    let out = left(&run(&mut p, 64, 64));
    let want: Vec<f32> = (0..40).map(|i| (20 + (5 + i) % 10) as f32 / 1024.0).collect();
    assert_eq!(&out[..40], &want[..]);
    assert!(out[40..].iter().all(|x| *x == 0.0));
}

#[test]
fn varispeed_reads_between_samples() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("clip", Source::clip(ramp_clip(1000), Interp::Cubic)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.set(t, Param::Speed, 0.5).unwrap();
    m.commit();
    m.play(t, PlayInfo { at: None, from: 100, ..PlayInfo::default() }).unwrap();
    m.commit();
    let out = left(&run(&mut p, 64, 64));
    // a straight line stays straight with cubic interpolation
    for (i, v) in out.iter().enumerate() {
        let want = (100.0 + i as f32 * 0.5) / 1024.0;
        assert!((v - want).abs() < 1e-6, "{i}: {v} {want}");
    }
    // a clip at another rate plays at its own speed
    let half = Arc::new(Clip::from_planar(RATE / 2, &[&(0..1000).map(|i| i as f32 / 1024.0).collect::<Vec<_>>()]));
    m.set_source(t, Source::clip(half, Interp::Linear)).unwrap();
    m.set(t, Param::Speed, 1.0).unwrap();
    m.commit();
    m.play(t, PlayInfo::now()).unwrap();
    m.commit();
    let out = left(&run(&mut p, 8, 8));
    assert_eq!(out, [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5].map(|x| x / 1024.0));
}

#[test]
fn a_stereo_clip_keeps_its_sides() {
    let (mut m, mut p) = Mixer::new(cfg());
    let l: Vec<f32> = vec![0.25; 64];
    let r: Vec<f32> = vec![-0.5; 64];
    let t = m.add_track("st", Source::clip(Arc::new(Clip::from_planar(RATE, &[&l, &r])), Interp::Sinc)).unwrap();
    m.commit();
    m.play(t, PlayInfo::now()).unwrap();
    m.commit();
    let out = run(&mut p, 32, 32);
    // the middle of the clip (no edge of the filter): balance law, 0 dB in the middle
    assert!((out[2 * 20] - 0.25).abs() < 1e-3 && (out[2 * 20 + 1] + 0.5).abs() < 1e-3, "{:?}", &out[40..42]);
}

#[test]
fn automation_lanes() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("in", Source::input(0, false)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    let lane = Lane::new(vec![LanePoint { time: 0, value: 0.0, curve: Curve::Linear }, LanePoint { time: 1000, value: 1.0, curve: Curve::Linear }]);
    m.set_lane(t, Param::Gain, Some(lane)).unwrap();
    m.commit();
    // the input queue holds 8 blocks: 1024 frames
    m.input_feed().unwrap().push(&[1.0; 2 * 1024]);
    let out = left(&run(&mut p, 1024, 128));
    for i in [0usize, 1, 250, 999] {
        assert!((out[i] - i as f32 / 1000.0).abs() < 1e-6, "{i}: {}", out[i]);
    }
    assert_eq!(out[1010], 1.0);
}

#[test]
fn meters_and_loudness() {
    let (mut m, mut p) = Mixer::new(cfg());
    let t = m.add_track("t", Source::tone(Wave::Sine, 997.0, from_db(-20.0))).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.commit();
    run(&mut p, RATE as usize * 4, 128);
    let r = m.meter(t);
    assert!((to_db(r.peak[0]) - -20.0).abs() < 0.01, "{r:?}");
    assert!((to_db(r.rms[0]) - -23.01).abs() < 0.1, "{r:?}");
    assert_eq!(m.meter(t).peak, [0.0, 0.0], "peaks reset on read");
    let lo = m.loudness();
    assert!((lo.integrated - -20.0).abs() < 0.2, "{lo:?}");
    let s = m.stats();
    assert!(s.callbacks > 0 && s.worst_ns >= s.last_ns.min(s.worst_ns));
}

#[test]
fn input_from_the_null_host() {
    let host = Host::null();
    let (mut m, p) = Mixer::new(cfg());
    let t = m.add_track("mic", Source::input(0, true)).unwrap();
    m.set_pan_law(t, PanLaw::Balance).unwrap();
    m.commit();
    let feed = m.input_feed().unwrap();
    let mut input = host.open_input(&StreamConfig { buffer_frames: Some(64), ..Default::default() }, move |_| Box::new(feed)).unwrap();
    let mut out = host.open_output(&StreamConfig { buffer_frames: Some(64), ..Default::default() }, move |info| {
        assert_eq!((info.sample_rate, info.buffer_frames), (RATE, 64));
        Box::new(p)
    })
    .unwrap();
    let samples: Vec<f32> = (0..256).flat_map(|i| [i as f32 / 256.0, -(i as f32) / 256.0]).collect();
    let ic = input.null_clock().unwrap();
    ic.feed(&samples);
    ic.run(256, |_| {});
    let got = out.null_clock().unwrap().render(256);
    assert_eq!(got, samples);
    assert_eq!(out.status().callbacks(), 4);
}

#[test]
fn null_host_devices_and_events() {
    let host = Host::null();
    assert_eq!(host.kind(), HostKind::Null);
    let d = host.default_device(Direction::Output).unwrap().unwrap();
    assert_eq!(d.id.0, rf_audio::device::null::CLOCK);
    let c = host.null_controls().unwrap();
    c.add_device("usb", "USB interface", Direction::Output);
    c.set_default("usb", Direction::Output);
    assert_eq!(host.events(), [DeviceEvent::DevicesChanged, DeviceEvent::DefaultChanged(Direction::Output)]);
    assert_eq!(host.default_device(Direction::Output).unwrap().unwrap().id.0, "usb");
    c.remove_device("usb", Direction::Output);
    let missing = StreamConfig { device: Some(DeviceId("usb".into())), ..Default::default() };
    let err = host.open_output(&missing, |_| Box::new(|_: &mut [f32], _: usize, _: &CallbackInfo| {})).err().unwrap();
    assert_eq!(err.kind, rf_audio::device::ErrorKind::NoDevice);
    // the threaded null device runs by itself
    let cfg = StreamConfig { device: Some(DeviceId(rf_audio::device::null::THREAD.into())), buffer_frames: Some(48), ..Default::default() };
    let s = host.open_output(&cfg, |_| Box::new(|o: &mut [f32], _: usize, _: &CallbackInfo| o.fill(0.0))).unwrap();
    let t = rf_util::time::Instant::now();
    while s.status().callbacks() < 3 && t.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(s.status().callbacks() >= 3);
    drop(s);
}

#[test]
fn a_full_queue_waits_in_the_mixer() {
    let (mut m, mut p) = Mixer::new(MixerConfig { queue: 16, ..cfg() });
    let t = m.add_track("t", Source::silence()).unwrap();
    m.commit();
    for i in 0..100 {
        m.set_gain(t, i as f32 / 100.0).unwrap();
    }
    m.commit();
    assert!(m.pending() > 0);
    while m.pending() > 0 {
        run(&mut p, 128, 128);
        m.commit();
    }
    assert_eq!(m.value(t, Param::Gain), Some(0.99));
}
