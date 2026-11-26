//! Demo data: a small composition with layers, keys, an audio clip and a
//! video clip. The sound and the pictures are made here, with no files.
//! Used by the example, the modeler and the tests.

use crate::model::{Audio, BlendMode, Interp, Keyframe, LayerKind, Marker, Property, Thumbnail, Timeline, Track, TrackKind, Video};

/// After Effects style label colors.
pub const PINK: u32 = 0xFFB5_8A9A;
pub const GREEN: u32 = 0xFF7F_A06C;
pub const BLUE: u32 = 0xFF6E_8FBD;
pub const BROWN: u32 = 0xFFA5_8566;
/// Final Cut style clip colors.
pub const CLIP_AUDIO: u32 = 0xFF2F_9E63;
pub const CLIP_VIDEO: u32 = 0xFF3D_6FC2;

/// Samples per second of the demo sound.
const RATE: f64 = 8000.0;

/// A small random number generator (the same numbers every run).
struct Rng(u32);

impl Rng {
    /// -1..1
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

/// Music-like sound: a beat, a bass note and some noise, with a build-up.
pub fn music(seconds: f64, seed: u32) -> Audio {
    let mut rng = Rng(seed);
    let n = (seconds * RATE) as usize;
    let samples = (0..n)
        .map(|i| {
            let t = i as f64 / RATE;
            // a kick every half second, a hat between
            let beat = (t * 2.0).fract();
            let kick = (-beat * 14.0).exp() * (std::f64::consts::TAU * 60.0 * t).sin();
            let hat = (-((t * 2.0 + 0.5).fract()) * 30.0).exp() * rng.next() as f64 * 0.5;
            let bass = (std::f64::consts::TAU * 110.0 * t).sin() * 0.25 * (0.6 + 0.4 * (t * 0.8).sin());
            // louder towards the middle, a break near the end
            let level = (0.35 + 0.65 * (t / seconds * std::f64::consts::PI).sin()) * if (t / seconds - 0.78).abs() < 0.04 { 0.15 } else { 1.0 };
            ((kick * 0.8 + hat + bass + rng.next() as f64 * 0.04) * level).clamp(-1.0, 1.0) as f32
        })
        .collect();
    Audio::new(RATE, samples)
}

/// Speech-like sound: bursts of a buzzing tone with pauses.
pub fn speech(seconds: f64, seed: u32) -> Audio {
    let mut rng = Rng(seed);
    let n = (seconds * RATE) as usize;
    let mut samples = Vec::with_capacity(n);
    let (mut level, mut target, mut left, mut pitch) = (0.0f64, 0.0f64, 0usize, 140.0f64);
    for i in 0..n {
        if left == 0 {
            // a new syllable or a pause
            let r = rng.next();
            target = if r > -0.25 { 0.18 + 0.6 * rng.next().abs() as f64 } else { 0.0 };
            left = (RATE * (0.06 + 0.16 * rng.next().abs() as f64)) as usize;
            pitch = 110.0 + 80.0 * rng.next().abs() as f64;
        }
        left -= 1;
        level += (target - level) * 0.004;
        let t = i as f64 / RATE;
        let tone = (std::f64::consts::TAU * pitch * t).sin() * 0.6 + (std::f64::consts::TAU * pitch * 2.7 * t).sin() * 0.3;
        // the voice wobbles a few times per second
        let wobble = 0.72 + 0.28 * (std::f64::consts::TAU * 5.5 * t).sin();
        samples.push(((tone * 1.1 + rng.next() as f64 * 0.25) * level * wobble).clamp(-1.0, 1.0) as f32);
    }
    Audio::new(RATE, samples)
}

/// Pictures of a small scene: a sun moving over hills while the sky turns
/// from day to dusk.
pub fn thumbnails(count: usize, width: u32, height: u32) -> Vec<Thumbnail> {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    (0..count)
        .map(|i| {
            let phase = i as f32 / count.max(2).saturating_sub(1) as f32;
            let top = mix([0.20, 0.45, 0.85], [0.16, 0.10, 0.32], phase);
            let low = mix([0.72, 0.86, 0.98], [0.98, 0.55, 0.30], phase);
            let (sx, sy) = (0.15 + 0.7 * phase, 0.30 + 0.35 * phase);
            let mut pixels = Vec::with_capacity((width * height) as usize);
            for y in 0..height {
                for x in 0..width {
                    let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
                    let mut c = mix(top, low, (v * 1.4).min(1.0));
                    // the sun and its glow
                    let d = ((u - sx) * width as f32 / height as f32).hypot(v - sy);
                    c = mix(c, [1.0, 0.93, 0.70], (1.0 - d * 3.2).clamp(0.0, 1.0).powi(2) * 0.8);
                    if d < 0.085 {
                        c = [1.0, 0.96, 0.82];
                    }
                    // two rows of hills
                    let far = 0.68 + 0.07 * (u * 7.0 + 1.0).sin() + 0.03 * (u * 17.0).sin();
                    let near = 0.82 + 0.06 * (u * 4.0 + 2.5).sin();
                    if v > far {
                        c = mix([0.20, 0.36, 0.30], [0.16, 0.14, 0.24], phase);
                    }
                    if v > near {
                        c = mix([0.12, 0.25, 0.16], [0.08, 0.07, 0.13], phase);
                    }
                    let b = |f: f32| (f.clamp(0.0, 1.0) * 255.0) as u32;
                    pixels.push(0xFF00_0000 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2]));
                }
            }
            Thumbnail { width, height, pixels }
        })
        .collect()
}

/// The demo composition: ten seconds at 25 fps.
pub fn timeline() -> Timeline {
    let mut t = Timeline::new(25.0, 0.0, 250.0);
    t.playhead = 62.0;
    t.work_area = (0.0, 200.0);
    t.markers = vec![Marker { time: 50.0, name: "Intro".into(), color: 0xFFE0_A030 }, Marker { time: 150.0, name: "Drop".into(), color: 0xFFD0_5050 }];
    let ease = Interp::EasyEase;

    let mut title = Track::layer("Title", LayerKind::Text, PINK, 0.0, 250.0)
        .with(
            Property::new("Position", 2).precision(1).value(&[960.0, 540.0]).keys_from([
                Keyframe::new(0.0, &[-200.0, 540.0]).interp_in_out(Interp::Linear, ease),
                Keyframe::new(30.0, &[960.0, 540.0]).interp(ease),
                Keyframe::new(110.0, &[960.0, 500.0]).interp(Interp::AutoBezier),
                Keyframe::new(170.0, &[960.0, 540.0]).interp_in_out(ease, Interp::Linear),
                Keyframe::new(200.0, &[2200.0, 540.0]),
            ]),
        )
        .with(Property::new("Opacity", 1).unit("%").range(0.0, 100.0).precision(0).value(&[100.0]).keys_from([
            Keyframe::new(0.0, &[0.0]),
            Keyframe::new(20.0, &[100.0]).interp(ease),
            Keyframe::new(180.0, &[100.0]).interp_in_out(Interp::Linear, Interp::Hold),
            Keyframe::new(205.0, &[0.0]).interp_in_out(Interp::Hold, Interp::Linear),
        ]))
        .expanded(true);
    title.matte = Some(1);
    title.selected = true;

    let mut mask = Track::layer("Mask", LayerKind::Shape, GREEN, 10.0, 215.0)
        .with(Property::new("Rotation", 1).unit("°").precision(1).keys_from([
            Keyframe::new(10.0, &[0.0]).interp(Interp::AutoBezier),
            Keyframe::new(70.0, &[90.0]).interp(Interp::AutoBezier),
            Keyframe::new(120.0, &[45.0]).bezier((-18.0, -30.0), (22.0, 36.0)),
            Keyframe::new(190.0, &[360.0]).interp(ease),
        ]))
        .with(Property::new("Scale", 1).unit("%").precision(0).value(&[100.0]).keys_from([Keyframe::new(40.0, &[80.0]).interp(ease), Keyframe::new(95.0, &[120.0]).interp(ease), Keyframe::new(140.0, &[100.0]).interp(ease)]))
        .expanded(true);
    mask.parent = Some(2);
    mask.mode = BlendMode::Screen;

    let rig = Track::layer("Camera Rig", LayerKind::Null, BLUE, 0.0, 250.0)
        .with(Property::new("Position", 2).precision(1).value(&[0.0, 0.0]).keys_from([Keyframe::new(0.0, &[0.0, 0.0]).interp(ease), Keyframe::new(125.0, &[40.0, -12.0]).interp(ease), Keyframe::new(250.0, &[0.0, 0.0]).interp(ease)]))
        .with(Property::new("Rotation", 1).unit("°").precision(1).value(&[0.0]));

    let mut background = Track::layer("Background", LayerKind::Solid, BROWN, 0.0, 250.0).with(Property::new("Opacity", 1).unit("%").range(0.0, 100.0).precision(0).value(&[100.0]));
    background.locked = true;

    let mut video = Track::new("Interview-HD", TrackKind::Video(Video { thumbnails: thumbnails(16, 64, 36), audio: Some(speech(8.4, 11)) }), CLIP_VIDEO, 20.0, 230.0);
    video.markers = vec![Marker { time: 96.0, name: "Cut".into(), color: 0xFF4A_9CFF }];

    let mut voice = Track::new("Special People-SD", TrackKind::Audio(speech(5.8, 3)), CLIP_AUDIO, 24.0, 169.0);
    voice.connected = true;
    let mut score = Track::new("Untitled-7", TrackKind::Audio(music(5.0, 7)), CLIP_AUDIO, 118.0, 243.0);
    score.connected = true;

    t.tracks = vec![title, mask, rig, background, video, voice, score];
    t
}

/// A big composition to measure with: `layers` open layers with two
/// properties each and `keys` keys per property.
pub fn stress(layers: usize, keys: usize) -> Timeline {
    let mut t = Timeline::new(25.0, 0.0, 1000.0);
    let kinds = [Interp::Linear, Interp::EasyEase, Interp::AutoBezier, Interp::Hold];
    for l in 0..layers {
        let mut track = Track::layer(&format!("Layer {}", l + 1), LayerKind::Solid, [PINK, GREEN, BLUE, BROWN][l % 4], 0.0, 1000.0).expanded(true);
        for (p, name) in ["Position", "Opacity"].into_iter().enumerate() {
            let dims = 2 - p;
            let mut prop = Property::new(name, dims);
            for k in 0..keys {
                let time = ((k * 1000) as f64 / keys as f64 + (l * 3 + p * 5) as f64).round().min(1000.0);
                let v = ((k * 37 + l * 11 + p * 5) % 100) as f64;
                prop.add_key(Keyframe::new(time, &[v, 100.0 - v]).interp(kinds[(k + l) % kinds.len()]));
            }
            track.properties.push(prop);
        }
        t.tracks.push(track);
    }
    t
}
