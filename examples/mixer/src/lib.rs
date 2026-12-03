//! A 16-track mixer: renderfi for the UI, rf-audio for the sound.
//!
//! Each strip has a meter, a fader, a pan knob, mute and solo. Tracks play
//! test tones and short loops made in code (no audio files). Some tracks
//! send to an effect return bus; everything ends in the master.
//!
//! The UI never waits for the audio thread: a fader move becomes a
//! smoothed gain change in the mixer's lock-free queue, and the meters are
//! read from atomics once per frame and shown with ballistics.
//!
//! [`Desk`] is the mixer and its UI logic (no window), [`App`] puts it in a
//! window. The tests drive both on the headless platform and run the audio
//! on the null host's test clock; `main.rs` plays through the real device.

pub mod widgets;

use renderfi::{Action, Ui};
use rf_app::AppWindow;
use rf_audio::{Ballistics, Clip, Interp, Mixer, MixerConfig, ChannelId, PlayInfo, Processor, SendPoint, Source, Wave, from_db, to_db};
use rf_platform as pf;
use std::sync::Arc;
use std::time::Duration;
use renderfi::time::Instant;

/// Tracks on the desk.
pub const TRACKS: usize = 16;
/// The strip of the effect return, then the master.
pub const RETURN: usize = TRACKS;
pub const MASTER: usize = TRACKS + 1;

const CSS: &str = r#"
box { flex-direction: column }
.desk { width: 100%; height: 100%; background-color: #17181c; color: #d8dae0; font-size: 11; padding: 8; gap: 6; --rf-accent: #4a8cff }
.strips { flex-direction: row; gap: 3; flex-grow: 1 }
.strip { width: 58; padding: 6 4; gap: 6; align-items: center; background-color: #22242a; border-radius: 4 }
.strip.bus { background-color: #262a35 }
.strip.master { background-color: #2d2a24; width: 66 }
.name { font-weight: bold; color: #f0f1f4 }
.buttons { flex-direction: row; gap: 3 }
.btn { width: 22; height: 18; border-radius: 3; background-color: #33363e; align-items: center; justify-content: center; cursor: pointer }
.btn:hover { background-color: #3f434c }
.mute.on { background-color: #e5484d; color: #ffffff }
.solo.on { background-color: #ffc53d; color: #1b1b1b }
.levels { flex-direction: row; gap: 4; flex-grow: 1 }
mix-meter { width: 14; height: 100% }
mix-fader { width: 26; height: 100% }
mix-knob { width: 30; height: 30 }
.db { color: #9a9ca5; font-variant-numeric: tabular-nums }
.status { flex-direction: row; gap: 16; color: #9a9ca5 }
"#;

/// A loop made in code: `beats` beats at 120 BPM with a hit on each beat.
fn drum_loop(rate: u32, beats: usize, hit: impl Fn(f32, &mut u32) -> f32) -> Arc<Clip> {
    let beat = rate as usize / 2;
    let mut noise = 0x2468_ace1u32;
    let mut s = vec![0.0f32; beat * beats];
    for b in 0..beats {
        for i in 0..beat {
            s[b * beat + i] = hit(i as f32 / rate as f32, &mut noise);
        }
    }
    Arc::new(Clip::from_planar(rate, &[&s]))
}

fn white(x: &mut u32) -> f32 {
    *x ^= *x << 13;
    *x ^= *x >> 17;
    *x ^= *x << 5;
    (*x as i32) as f32 / 2_147_483_648.0
}

/// A stereo chord, four seconds, slightly different on each side.
fn chord(rate: u32) -> Arc<Clip> {
    let n = rate as usize * 4;
    let tau = std::f32::consts::TAU;
    let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let env = (t * 0.8).min(1.0) * (1.0 - (t / 4.0)).max(0.0);
        for (k, f) in [261.6f32, 329.6, 392.0, 493.9].iter().enumerate() {
            l[i] += (tau * f * t).sin() * 0.08 * env;
            r[i] += (tau * f * 1.003 * t + k as f32).sin() * 0.08 * env;
        }
    }
    Arc::new(Clip::from_planar(rate, &[&l, &r]))
}

/// The mixer and the UI logic of the desk.
pub struct Desk {
    pub mixer: Mixer,
    pub tracks: Vec<ChannelId>,
    pub ret: ChannelId,
    names: Vec<String>,
    meters: Vec<[Ballistics; 2]>,
}

impl Desk {
    /// The desk's mixer with its 16 tracks, and the processor for the
    /// audio thread.
    pub fn new(cfg: MixerConfig) -> (Desk, Processor) {
        let rate = cfg.sample_rate;
        let (mut mixer, processor) = Mixer::new(cfg);
        let tau = std::f32::consts::TAU;
        let kick = drum_loop(rate, 4, |t, _| {
            let f = 50.0 + 120.0 * (-t * 30.0).exp();
            (tau * f * t).sin() * (-t * 7.0).exp() * 0.9
        });
        let snare = drum_loop(rate, 4, |t, n| {
            let t = t - 0.25;
            if t < 0.0 { 0.0 } else { (white(n) * 0.5 + (tau * 190.0 * t).sin() * 0.3) * (-t * 18.0).exp() }
        });
        let hat = drum_loop(rate, 8, |t, n| white(n) * (-t * 60.0).exp() * 0.3);
        let sources: [(&str, Source); TRACKS] = [
            ("Kick", Source::clip(kick, Interp::Cubic)),
            ("Snare", Source::clip(snare, Interp::Cubic)),
            ("Hats", Source::clip(hat, Interp::Cubic)),
            ("Bass", Source::tone(Wave::Saw, 55.0, 0.18)),
            ("Pad 1", Source::tone(Wave::Sine, 220.0, 0.08)),
            ("Pad 2", Source::tone(Wave::Sine, 277.2, 0.07)),
            ("Pad 3", Source::tone(Wave::Sine, 329.6, 0.07)),
            ("Pad 4", Source::tone(Wave::Triangle, 440.0, 0.05)),
            ("Lead", Source::tone(Wave::Square, 880.0, 0.03)),
            ("Air", Source::tone(Wave::Noise, 0.0, 0.01)),
            ("Sub", Source::tone(Wave::Sine, 41.2, 0.2)),
            ("Chord", Source::clip(chord(rate), Interp::Sinc)),
            ("Bell 1", Source::tone(Wave::Sine, 1318.5, 0.02)),
            ("Bell 2", Source::tone(Wave::Sine, 1760.0, 0.015)),
            ("Bell 3", Source::tone(Wave::Triangle, 2637.0, 0.01)),
            ("Bell 4", Source::tone(Wave::Sine, 3520.0, 0.008)),
        ];
        let ret = mixer.add_bus("FX return").expect("bus");
        let mut tracks = Vec::new();
        let mut names = Vec::new();
        for (i, (name, src)) in sources.into_iter().enumerate() {
            let looping = matches!(i, 0 | 1 | 2 | 11);
            let t = mixer.add_track(name, src).expect("track");
            let pan = [0.0, 0.1, 0.35, 0.0, -0.6, -0.2, 0.2, 0.6, 0.15, 0.0, 0.0, 0.0, -0.8, -0.3, 0.3, 0.8][i];
            let _ = mixer.set_pan(t, pan);
            if looping {
                let _ = mixer.set_loop(t, Some((0, u64::MAX)));
            }
            if i % 3 == 1 {
                let _ = mixer.add_send(t, ret, 0.3, SendPoint::PostFader);
            }
            tracks.push(t);
            names.push(name.to_string());
        }
        let _ = mixer.set_gain(ret, 0.5);
        mixer.commit();
        for (i, &t) in tracks.iter().enumerate() {
            if matches!(i, 0 | 1 | 2 | 11) {
                let _ = mixer.play(t, PlayInfo::now());
            }
        }
        mixer.commit();
        let meters = vec![[Ballistics::default(); 2]; TRACKS + 2];
        (Desk { mixer, tracks, ret, names, meters }, processor)
    }

    /// The node of a strip.
    pub fn node(&self, strip: usize) -> Option<ChannelId> {
        match strip {
            s if s < TRACKS => self.tracks.get(s).copied(),
            RETURN => Some(self.ret),
            MASTER => Some(ChannelId::MASTER),
            _ => None,
        }
    }

    fn strip_markup(&self, i: usize, name: &str, class: &str) -> String {
        let node = self.node(i).expect("strip");
        let pos = widgets::fader_pos(self.mixer.value(node, rf_audio::Param::Gain).unwrap_or(1.0));
        let pan = self.mixer.value(node, rf_audio::Param::Pan).unwrap_or(0.0);
        let knob = if i == MASTER { r#"<box style="height: 30"/>"#.to_string() } else { format!(r#"<mix-knob id="pan-{i}" value="{pan}" strip="{i}"/>"#) };
        let buttons = match i {
            MASTER => r#"<box style="height: 18"/>"#.to_string(),
            RETURN => format!(r#"<box class="buttons"><box id="mute-{i}" class="btn mute" on-click="mute-{i}"><text>M</text></box></box>"#),
            _ => format!(r#"<box class="buttons"><box id="mute-{i}" class="btn mute" on-click="mute-{i}"><text>M</text></box><box id="solo-{i}" class="btn solo" on-click="solo-{i}"><text>S</text></box></box>"#),
        };
        format!(
            r#"<box id="strip-{i}" class="strip {class}"><text class="name">{name}</text>{knob}{buttons}<box class="levels"><mix-meter id="meter-{i}"/><mix-fader id="fader-{i}" value="{pos}" strip="{i}"/></box><text class="db" text={{db{i}}}/></box>"#
        )
    }

    /// The desk's markup.
    pub fn markup(&self) -> String {
        let mut strips = String::new();
        for (i, name) in self.names.iter().enumerate() {
            strips += &self.strip_markup(i, name, "");
        }
        strips += &self.strip_markup(RETURN, "FX", "bus");
        strips += &self.strip_markup(MASTER, "Master", "master");
        format!(r#"<box class="desk"><box class="strips">{strips}</box><box class="status"><text text={{loudness}}/><text text={{load}}/></box></box>"#)
    }

    /// A `Ui` with the desk in it.
    pub fn new_ui(&mut self) -> Ui {
        let mut ui = Ui::new();
        widgets::register(&mut ui);
        ui.set_stylesheet("mixer", CSS).expect("css");
        let root = ui.load_markup(&self.markup()).expect("markup");
        ui.set_root(root).expect("root");
        for i in 0..TRACKS + 2 {
            self.show_db(&mut ui, i);
        }
        ui
    }

    fn show_db(&self, ui: &mut Ui, strip: usize) {
        let Some(node) = self.node(strip) else { return };
        let db = to_db(self.mixer.value(node, rf_audio::Param::Gain).unwrap_or(0.0));
        let text = if db == f32::NEG_INFINITY { "-inf".to_string() } else { format!("{db:+.1}") };
        ui.set_data(&format!("db{strip}"), text);
    }

    /// One action of the UI. False when it was not the desk's.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let name = &*a.name;
        let parse = |p: &renderfi::Value| -> Option<(usize, f32)> {
            let s = p.as_str()?;
            let (i, v) = s.split_once(':')?;
            Some((i.parse().ok()?, v.parse().ok()?))
        };
        match name {
            "fader" => {
                let Some((strip, pos)) = parse(&a.payload) else { return false };
                let Some(node) = self.node(strip) else { return false };
                let _ = self.mixer.set_gain(node, widgets::fader_gain(pos));
                self.show_db(ui, strip);
            }
            "pan" => {
                let Some((strip, v)) = parse(&a.payload) else { return false };
                let Some(node) = self.node(strip) else { return false };
                let _ = self.mixer.set_pan(node, v);
            }
            _ => {
                let Some((kind, idx)) = name.split_once('-') else { return false };
                let Ok(strip) = idx.parse::<usize>() else { return false };
                let Some(node) = self.node(strip) else { return false };
                let (mute, solo) = self.mixer.mute_solo(node).unwrap_or_default();
                match kind {
                    "mute" => {
                        let _ = self.mixer.set_mute(node, !mute);
                        if let Some(b) = ui.find(&format!("mute-{strip}")) {
                            let _ = ui.set_class(b, "on", !mute);
                        }
                    }
                    "solo" => {
                        let _ = self.mixer.set_solo(node, !solo);
                        if let Some(b) = ui.find(&format!("solo-{strip}")) {
                            let _ = ui.set_class(b, "on", !solo);
                        }
                    }
                    _ => return false,
                }
            }
        }
        self.mixer.commit();
        true
    }

    /// Once per frame: send waiting changes, read the meters and show them.
    pub fn tick(&mut self, ui: &mut Ui, dt: f32) {
        self.mixer.commit();
        for strip in 0..TRACKS + 2 {
            let Some(node) = self.node(strip) else { continue };
            let r = self.mixer.meter(node);
            let b = &mut self.meters[strip];
            b[0].update(r.peak[0], dt);
            b[1].update(r.peak[1], dt);
            let levels = [(b[0].level_db, b[0].hold_db), (b[1].level_db, b[1].hold_db)];
            if let Some(m) = ui.find(&format!("meter-{strip}")) {
                ui.with_native::<widgets::Meter, _>(m, |w, cx| {
                    if w.show(levels, r.clips > 0) {
                        cx.request_repaint();
                    }
                });
            }
        }
        let lo = self.mixer.loudness();
        let f = |v: f32| if v.is_finite() { format!("{v:.1}") } else { "-inf".into() };
        ui.set_data("loudness", format!("Loudness  M {}  S {}  I {} LUFS", f(lo.momentary), f(lo.short_term), f(lo.integrated)));
        let s = self.mixer.stats();
        ui.set_data("load", format!("Audio load {:.1}%  worst callback {:.0} us  overruns {}", s.load * 100.0, s.worst_ns as f64 / 1000.0, s.overruns));
    }

    /// The current meter levels of a strip (bar dB of each side).
    pub fn meter_db(&self, strip: usize) -> [f32; 2] {
        let b = &self.meters[strip];
        [b[0].level_db, b[1].level_db]
    }
}

/// The desk in a window.
pub struct App {
    pub win: AppWindow,
    pub desk: Desk,
    last: Instant,
}

impl App {
    pub fn open(platform: &mut pf::Platform, mut desk: Desk) -> Result<App, pf::Error> {
        let desc = pf::WindowDesc { title: "Mixer".into(), width: 1220, height: 460, app_id: "renderfi.mixer".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let ui = desk.new_ui();
        let win = AppWindow::open(platform, &desc, ui, None)?;
        Ok(App { win, desk, last: Instant::now() })
    }

    /// One event; false to quit.
    pub fn event(&mut self, event: pf::Event) -> bool {
        if let pf::Event::CloseRequested { .. } = event {
            return false;
        }
        for a in self.win.event(&event) {
            self.desk.action(&mut self.win.ui, &a);
        }
        true
    }

    /// Meters and drawing, once per display frame.
    pub fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.frame_dt(dt);
    }

    /// A frame `dt` seconds after the last one (tests run audio faster
    /// than the wall clock, so they give the audio's time).
    pub fn frame_dt(&mut self, dt: f32) {
        self.desk.tick(&mut self.win.ui, dt);
        self.win.draw();
    }

    /// How long the loop may sleep: about one display frame, so the meters move.
    pub fn timeout(&self) -> Duration {
        self.win.timeout().unwrap_or(Duration::from_millis(16)).min(Duration::from_millis(16))
    }
}

/// The gain of a fader position in dB (for tests and labels).
pub fn fader_db(pos: f32) -> f32 {
    to_db(widgets::fader_gain(pos))
}

/// dB to a fader position.
pub fn db_pos(db: f32) -> f32 {
    widgets::fader_pos(from_db(db))
}
