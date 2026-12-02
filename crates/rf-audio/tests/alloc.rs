//! Proof that the audio thread never allocates or frees.
//!
//! A counting allocator counts every allocation, reallocation and free made
//! while a thread-local flag is on. The flag is on only inside the audio
//! callback. The app's thread meanwhile changes everything: gains, pans,
//! mutes, solos, sends, automation, clips, new tracks and buses (graph
//! swaps), removals. The count must stay zero.

use rf_audio::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;

static COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static IN_AUDIO: Cell<bool> = const { Cell::new(false) };
}

fn note() {
    // `try_with`: the thread-local may be gone while a thread ends
    if IN_AUDIO.try_with(|f| f.get()).unwrap_or(false) {
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: passes every call to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        note();
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// The processor with the flag on around each callback.
struct Watched(Processor);

impl OutputCallback for Watched {
    fn process(&mut self, out: &mut [f32], channels: usize, info: &CallbackInfo) {
        IN_AUDIO.with(|f| f.set(true));
        self.0.process(out, channels, info);
        IN_AUDIO.with(|f| f.set(false));
    }
}

fn clip(seed: u32) -> Arc<Clip> {
    let mut x = seed.max(1);
    let s: Vec<f32> = (0..9000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32) - 0.5
        })
        .collect();
    Arc::new(Clip::from_planar(44_100, &[&s, &s]))
}

/// Builds a busy mixer, then changes it in every way while `step` runs the
/// audio callback.
fn exercise(m: &mut Mixer, mut step: impl FnMut(&mut Mixer)) {
    let bus = m.add_bus("verb").unwrap();
    let group = m.add_bus("group").unwrap();
    m.set_output(group, bus).unwrap();
    let mut tracks = Vec::new();
    for i in 0..32 {
        let src = match i % 4 {
            0 => Source::tone(Wave::Saw, 50.0 + i as f32 * 10.0, 0.1),
            1 => Source::clip(clip(i), Interp::Sinc),
            2 => Source::clip(clip(i), Interp::Cubic),
            _ => Source::input(0, true),
        };
        let t = m.add_track(&format!("t{i}"), src).unwrap();
        m.add_send(t, bus, 0.2, if i % 2 == 0 { SendPoint::PostFader } else { SendPoint::PreFader }).unwrap();
        if i % 3 == 0 {
            m.set_output(t, group).unwrap();
        }
        if i % 4 == 1 {
            m.set_loop(t, Some((100, 8000))).unwrap();
        }
        tracks.push(t);
    }
    m.commit();
    for &t in &tracks {
        m.play(t, PlayInfo::now()).unwrap();
    }
    m.commit();
    for round in 0..60u32 {
        let now = m.position();
        let t = tracks[round as usize % tracks.len()];
        m.set_gain(t, (round % 7) as f32 / 7.0).unwrap();
        m.set_pan(t, (round % 5) as f32 / 2.5 - 1.0).unwrap();
        m.set(t, Param::Speed, 0.5 + (round % 4) as f32 * 0.4).unwrap();
        m.schedule(t, Param::Gain, ParamEvent::Ramp { start: now + 64, end: now + 900, value: 0.7, curve: Curve::Exponential }).unwrap();
        m.set_mute(t, round % 2 == 0).unwrap();
        m.set_solo(tracks[3], round % 9 == 0).unwrap();
        if round % 10 == 0 {
            // a change of shape: a new graph is compiled and swapped in
            let n = m.add_track("extra", Source::tone(Wave::Sine, 300.0, 0.1)).unwrap();
            m.add_send(n, bus, 0.5, SendPoint::PostFader).unwrap();
            let lane = Lane::new((0..50).map(|k| LanePoint { time: now + k * 100, value: (k % 2) as f32, curve: Curve::SCurve }).collect());
            m.set_lane(n, Param::Pan, Some(lane)).unwrap();
            tracks.push(n);
        }
        if round % 15 == 7 {
            let gone = tracks.remove(5);
            m.remove(gone).unwrap();
            m.set_source(tracks[6], Source::clip(clip(round), Interp::Linear)).unwrap();
            m.play(tracks[6], PlayInfo { at: Some(now + 33), from: 10, ..PlayInfo::default() }).unwrap();
        }
        if round % 20 == 19 {
            m.reset_loudness();
        }
        // a burst of starts: more than the voices (steals) and than the
        // queue (drops), and a stop
        if round % 6 == 2 {
            for k in 0..80 {
                m.play(tracks[1], PlayInfo::at(now + k * 7)).unwrap();
            }
            m.stop(tracks[1], Some(now + 300)).unwrap();
        }
        m.commit();
        step(m);
        let _ = m.meter(t);
        let _ = m.loudness();
    }
}

/// One test, so the counter is not shared with another test running at
/// the same time.
#[test]
fn no_allocation_on_the_audio_thread() {
    // the counter works: an allocation with the flag on is counted
    IN_AUDIO.with(|f| f.set(true));
    drop(std::hint::black_box(Box::new(7u64)));
    IN_AUDIO.with(|f| f.set(false));
    assert_eq!(COUNT.swap(0, Ordering::Relaxed), 2);
    test_clock();
    real_thread();
}

fn test_clock() {
    let (mut m, p) = Mixer::new(MixerConfig { max_frames: 256, ..MixerConfig::default() });
    let mut feed = m.input_feed().unwrap();
    let mut w = Watched(p);
    let mut out = vec![0.0f32; 256 * 2];
    // odd sizes too: callbacks bigger than max_frames are cut inside
    let sizes = [128usize, 256, 77, 512, 1];
    let mut k = 0;
    COUNT.store(0, Ordering::Relaxed);
    exercise(&mut m, |_| {
        for _ in 0..4 {
            let n = sizes[k % sizes.len()];
            k += 1;
            feed.push(&vec![0.1; n * 2]);
            out.resize(n * 2, 0.0);
            w.process(&mut out, 2, &CallbackInfo::default());
        }
    });
    assert_eq!(COUNT.load(Ordering::Relaxed), 0, "the audio callback allocated or freed");
    assert!(m.stats().callbacks >= 240);
    let s = m.stats();
    assert!(s.starts_stolen > 0 && s.starts_dropped > 0 && s.peak_voices >= 16, "{s:?}");
    assert_eq!(m.stats().leaked, 0);
}

fn real_thread() {
    let host = Host::null();
    let (mut m, p) = Mixer::new(MixerConfig { max_frames: 64, ..MixerConfig::default() });
    let cfg = StreamConfig { device: Some(DeviceId(rf_audio::device::null::THREAD.into())), buffer_frames: Some(64), ..Default::default() };
    let stream = host.open_output(&cfg, move |_| Box::new(Watched(p))).unwrap();
    exercise(&mut m, |m| {
        // let the audio thread run a few callbacks with the changes
        let start = m.stats().callbacks;
        let t = rf_util::time::Instant::now();
        while m.stats().callbacks < start + 2 && t.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });
    drop(stream);
    assert_eq!(COUNT.load(Ordering::Relaxed), 0, "the audio thread allocated or freed");
    assert!(m.stats().callbacks >= 100);
}
