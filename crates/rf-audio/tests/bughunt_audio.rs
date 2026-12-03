//! Bug hunt: the mixer, the clip player and the decoders. No device, no sound:
//! the processor renders into a buffer.

use rf_audio::decode::{flac, wav};
use rf_audio::*;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

fn run(p: &mut Processor, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    for chunk in out.chunks_mut(128 * 2) {
        p.render(chunk, 2);
    }
    out
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0.0f32, |a, b| a.max(b.abs()))
}

/// BUG: `Mixer::commit` puts a new graph at the FRONT of the pending
/// commands. When the command queue is full, the graph of the commit before
/// is still at the front. The newer graph then goes before the older one,
/// and the audio thread applies them in the wrong order: the OLD graph is
/// the one that stays. Here the second track (the tone) is never heard.
#[test]
fn two_shape_changes_with_a_full_queue_keep_the_newest_graph() {
    let cfg = MixerConfig { sample_rate: 48_000, max_frames: 128, smoothing_ms: 0.0, queue: 16, ..MixerConfig::default() };
    let (mut m, mut p) = Mixer::new(cfg);
    // fill the queue (16 places) and leave some commands waiting
    for i in 0..20 {
        m.set_gain(m.master(), 1.0 - i as f32 * 0.001).unwrap();
    }
    m.commit();
    assert!(m.pending() > 0, "the queue is full");
    // the audio thread does not run meanwhile (the stream is not started
    // yet, or it is late): two changes of shape, each with its commit
    let _silent = m.add_track("silent", Source::silence()).unwrap();
    m.commit();
    let tone = m.add_track("tone", Source::tone(Wave::Sine, 1000.0, 0.5)).unwrap();
    m.commit();
    // now the audio thread runs, and the app commits what was waiting
    for _ in 0..8 {
        run(&mut p, 128);
        m.commit();
    }
    assert_eq!(m.pending(), 0);
    let out = run(&mut p, 1024);
    let reading = m.meter(tone);
    assert!(peak(&out) > 0.1, "the tone track is in the mixer but is not heard: output peak {}, its meter {:?}", peak(&out), reading.peak);
}

/// The same with one shape change only: this works (the control).
#[test]
fn one_shape_change_with_a_full_queue_is_heard() {
    let cfg = MixerConfig { sample_rate: 48_000, max_frames: 128, smoothing_ms: 0.0, queue: 16, ..MixerConfig::default() };
    let (mut m, mut p) = Mixer::new(cfg);
    for i in 0..20 {
        m.set_gain(m.master(), 1.0 - i as f32 * 0.001).unwrap();
    }
    m.commit();
    m.add_track("tone", Source::tone(Wave::Sine, 1000.0, 0.5)).unwrap();
    m.commit();
    for _ in 0..8 {
        run(&mut p, 128);
        m.commit();
    }
    assert!(peak(&run(&mut p, 1024)) > 0.1);
}

/// BUG: `Mixer::set` and `Mixer::schedule` clamp a speed to 0..16, but a
/// `Lane` is taken as it is. A large speed in a lane gives a position step
/// of `u64::MAX` (the cast saturates), and `ps.pos += step` in
/// `engine/process.rs` (`segment`) overflows: a panic on the audio thread in
/// a debug build, a silent wrap in a release build.
#[test]
#[ignore = "bug: a speed lane with a large value overflows the play position"]
fn a_speed_lane_with_a_large_value_does_not_panic() {
    let cfg = MixerConfig { sample_rate: 48_000, max_frames: 128, smoothing_ms: 0.0, ..MixerConfig::default() };
    let (mut m, mut p) = Mixer::new(cfg);
    let clip = Arc::new(Clip::from_interleaved(48_000, 1, &vec![0.5f32; 4800]));
    let t = m.add_track("clip", Source::clip(clip, Interp::Linear)).unwrap();
    m.set_loop(t, Some((0, 4800))).unwrap();
    let lane = Lane::new(vec![LanePoint { time: 0, value: 1.0e12, curve: Curve::Hold }]);
    m.set_lane(t, Param::Speed, Some(lane)).unwrap();
    m.play(t, PlayInfo { at: None, from: 1, ..PlayInfo::default() }).unwrap();
    m.commit();
    let r = catch_unwind(AssertUnwindSafe(|| run(&mut p, 512)));
    assert!(r.is_ok(), "the audio callback panicked");
}

// ---------------------------------------------------------------------------
// Decoders: damaged files must give an error, never a panic.
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(rng: &mut Rng, good: &[u8]) -> Vec<u8> {
    let mut b = good.to_vec();
    for _ in 0..1 + rng.below(4) {
        if b.is_empty() {
            break;
        }
        let at = rng.below(b.len());
        match rng.below(6) {
            0 => b[at] = rng.next() as u8,
            1 => b[at] ^= 1 << rng.below(8),
            2 => b[at] = [0, 0xff, 0x7f, 0x80][rng.below(4)],
            3 => b.truncate(at),
            4 => {
                b.insert(at, rng.next() as u8);
            }
            _ => {
                // a run of the same byte: huge sizes and counts
                let v = [0u8, 0xff][rng.below(2)];
                let end = (at + 1 + rng.below(8)).min(b.len());
                b[at..end].fill(v);
            }
        }
    }
    b
}

fn crc8(data: &[u8]) -> u8 {
    let mut c = 0u8;
    for &b in data {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
        }
    }
    c
}

fn crc16(data: &[u8]) -> u16 {
    let mut c = 0u16;
    for &b in data {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 };
        }
    }
    c
}

/// A small valid FLAC file: 16 frames, stereo, 16 bits, 8000 Hz. The left
/// channel is a constant subframe, the right one a verbatim subframe.
/// Returns the file and the place of the audio frame in it.
fn tiny_flac() -> (Vec<u8>, usize) {
    let mut f = b"fLaC".to_vec();
    f.extend_from_slice(&[0x80, 0, 0, 34]);
    f.extend_from_slice(&16u16.to_be_bytes());
    f.extend_from_slice(&16u16.to_be_bytes());
    f.extend_from_slice(&[0; 6]);
    let x: u64 = (8000u64 << 44) | (1u64 << 41) | (15u64 << 36) | 16;
    f.extend_from_slice(&x.to_be_bytes());
    f.extend_from_slice(&[0; 16]);
    let frame_at = f.len();
    let mut fr = vec![0xff, 0xf8, 0x60, 0x10, 0x00, 15];
    fr.push(crc8(&fr));
    // constant subframe: 1000
    fr.push(0x00);
    fr.extend_from_slice(&1000i16.to_be_bytes());
    // verbatim subframe
    fr.push(0x02);
    for i in 0..16i16 {
        fr.extend_from_slice(&(i * 100 - 800).to_be_bytes());
    }
    let c = crc16(&fr);
    fr.extend_from_slice(&c.to_be_bytes());
    f.extend_from_slice(&fr);
    (f, frame_at)
}

/// Makes the two checksums of the (one) frame right again, so a damaged
/// frame gets past them and into the subframe decoder.
fn fix_crcs(b: &mut [u8], frame_at: usize) {
    if b.len() < frame_at + 10 {
        return;
    }
    b[frame_at + 6] = crc8(&b[frame_at..frame_at + 6]);
    let n = b.len();
    let c = crc16(&b[frame_at..n - 2]);
    b[n - 2..].copy_from_slice(&c.to_be_bytes());
}

#[test]
fn the_tiny_flac_file_is_valid() {
    let (f, _) = tiny_flac();
    let d = flac::decode(&f).unwrap();
    assert_eq!((d.sample_rate, d.channels, d.bits, d.frames()), (8000, 2, 16, 16));
    assert_eq!(d.samples[0], 1000.0 / 32768.0);
    assert_eq!(d.samples[1], -800.0 / 32768.0);
}

#[test]
fn damaged_flac_files_never_panic() {
    let (good, frame_at) = tiny_flac();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut failed = Vec::new();
    for round in 0..200_000 {
        let mut bad = mutate(&mut rng, &good);
        if round % 2 == 0 {
            fix_crcs(&mut bad, frame_at);
        }
        let r = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(d) = decode::decode(&bad) {
                // a decoded file must be usable as a clip
                let _ = Clip::from_decoded(&d);
            }
        }));
        if r.is_err() {
            failed.push(bad);
            if failed.len() >= 3 {
                break;
            }
        }
    }
    assert!(failed.is_empty(), "panics for: {failed:02x?}");
}

#[test]
fn damaged_wav_files_never_panic() {
    let tone: Vec<f32> = (0..40).map(|i| (i as f32 * 0.3).sin()).collect();
    let mut seeds = vec![
        wav::encode(8000, 2, &tone, wav::WavFormat::I16),
        wav::encode(8000, 1, &tone, wav::WavFormat::I24),
        wav::encode(8000, 2, &tone, wav::WavFormat::F32),
    ];
    // an RF64 file with a ds64 chunk
    let mut rf64 = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    rf64.extend_from_slice(&28u32.to_le_bytes());
    rf64.extend_from_slice(&[0; 8]);
    rf64.extend_from_slice(&16u64.to_le_bytes());
    rf64.extend_from_slice(&[0; 12]);
    rf64.extend_from_slice(&seeds[0][12..36]);
    rf64.extend_from_slice(b"data\xff\xff\xff\xff");
    rf64.extend_from_slice(&[1; 16]);
    assert_eq!(wav::decode(&rf64).unwrap().samples.len(), 8);
    seeds.push(rf64);
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let mut failed = Vec::new();
    for round in 0..200_000 {
        let bad = mutate(&mut rng, &seeds[round % seeds.len()]);
        let r = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(d) = decode::decode(&bad) {
                assert!(d.channels > 0 && d.sample_rate > 0);
                let _ = Clip::from_decoded(&d);
            }
        }));
        if r.is_err() {
            failed.push(bad);
            if failed.len() >= 3 {
                break;
            }
        }
    }
    assert!(failed.is_empty(), "panics for: {failed:02x?}");
}

/// The mixer with odd numbers: no panic for any block size or channel count.
#[test]
fn odd_block_sizes_and_channel_counts_do_not_panic() {
    let cfg = MixerConfig { sample_rate: 44_100, max_frames: 7, smoothing_ms: 3.0, input_channels: 1, ..MixerConfig::default() };
    let (mut m, mut p) = Mixer::new(cfg);
    let clip = Arc::new(Clip::from_interleaved(22_050, 2, &vec![0.25f32; 2 * 33]));
    for interp in [Interp::Linear, Interp::Cubic, Interp::Sinc] {
        let t = m.add_track("clip", Source::clip(clip.clone(), interp)).unwrap();
        m.set_loop(t, Some((30, 33))).unwrap();
        m.set(t, Param::Speed, 16.0).unwrap();
        m.play(t, PlayInfo { at: Some(3), from: 32, ..PlayInfo::default() }).unwrap();
    }
    let i = m.add_track("in", Source::input(5, true)).unwrap();
    let bus = m.add_bus("bus").unwrap();
    m.set_output(i, bus).unwrap();
    m.add_send(i, m.master(), 0.5, SendPoint::PreFader).unwrap();
    m.commit();
    for ch in [0usize, 1, 2, 3, 6] {
        for frames in [0usize, 1, 6, 7, 8, 50] {
            let mut out = vec![0.0f32; frames * ch.max(1) + 1];
            p.render(&mut out, ch);
        }
    }
    // an empty clip, looped and not
    let empty = Arc::new(Clip::from_interleaved(48_000, 2, &[]));
    let e = m.add_track("empty", Source::clip(empty, Interp::Sinc)).unwrap();
    m.set_loop(e, Some((0, 10))).unwrap();
    m.play(e, PlayInfo::now()).unwrap();
    m.commit();
    run(&mut p, 300);
    assert!(run(&mut p, 64).iter().all(|v| v.is_finite()));
}
