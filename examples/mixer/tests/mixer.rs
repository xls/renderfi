//! The mixer example on the headless platform, with the audio run on the
//! null host's test clock. No window on the desktop, no sound.

use mixer::{App, Desk, MASTER, TRACKS};
use rf_audio::{Host, MixerConfig, Param, StreamConfig};
use rf_platform as pf;
use std::time::Duration;

const BLOCK: u64 = 256;

struct Rig {
    p: pf::Platform,
    app: App,
    stream: rf_audio::Stream,
    _host: Host,
}

impl Rig {
    fn new() -> Rig {
        let host = Host::null();
        let mut desk = None;
        let stream = host
            .open_output(&StreamConfig { buffer_frames: Some(BLOCK as u32), ..Default::default() }, |info| {
                let (d, p) = Desk::new(MixerConfig::for_stream(info));
                desk = Some(d);
                Box::new(p)
            })
            .unwrap();
        let mut p = pf::Platform::headless();
        let app = App::open(&mut p, desk.unwrap()).unwrap();
        let mut rig = Rig { p, app, stream, _host: host };
        rig.pump();
        rig
    }

    /// Runs the window's events, then some audio, then one UI frame.
    fn pump(&mut self) {
        loop {
            let events = self.p.wait_events(Some(Duration::ZERO));
            if events.is_empty() {
                break;
            }
            for e in events {
                assert!(self.app.event(e));
            }
        }
        self.app.desk.mixer.commit();
        self.stream.null_clock().unwrap().run(BLOCK * 8, |_| {});
        // the meters fall with the audio's time, not the wall clock's
        self.app.frame_dt((BLOCK * 8) as f32 / 48_000.0);
    }

    fn center(&self, id: &str) -> (f32, f32) {
        let ui = &self.app.win.ui;
        let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().rect;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn rect(&self, id: &str) -> renderfi::Rect {
        let ui = &self.app.win.ui;
        ui.layout(ui.find(id).unwrap()).unwrap().rect
    }

    fn click(&mut self, id: &str) {
        let (x, y) = self.center(id);
        let window = self.app.win.id();
        let mods = pf::Modifiers::default();
        self.p.inject(pf::Event::PointerMoved { window, x, y });
        self.p.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods });
        self.p.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: false, mods });
        self.pump();
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let window = self.app.win.id();
        let mods = pf::Modifiers::default();
        self.p.inject(pf::Event::PointerMoved { window, x: from.0, y: from.1 });
        self.p.inject(pf::Event::PointerButton { window, x: from.0, y: from.1, button: pf::MouseButton::Left, pressed: true, mods });
        self.p.inject(pf::Event::PointerMoved { window, x: to.0, y: to.1 });
        self.p.inject(pf::Event::PointerButton { window, x: to.0, y: to.1, button: pf::MouseButton::Left, pressed: false, mods });
        self.pump();
    }

    /// Audio for a while, so the meters settle.
    fn settle(&mut self) {
        // 3 s of audio: a bar falls 26 dB per second, so from 0 dB to the
        // floor in under 3 s
        for _ in 0..72 {
            self.pump();
        }
    }

    fn level(&self, strip: usize) -> f32 {
        let [l, r] = self.app.desk.meter_db(strip);
        l.max(r)
    }
}

#[test]
fn sixteen_strips_meters_move_and_the_window_draws() {
    let mut rig = Rig::new();
    rig.settle();
    assert_eq!(rig.app.desk.tracks.len(), TRACKS);
    for i in 0..TRACKS {
        assert!(rig.app.win.ui.find(&format!("fader-{i}")).is_some());
        assert!(rig.level(i) > -60.0, "track {i} is silent: {}", rig.level(i));
    }
    assert!(rig.level(MASTER) > -30.0);
    assert!(rig.app.win.window.last_frame().is_some());
    let lo = rig.app.desk.mixer.loudness();
    assert!(lo.momentary.is_finite(), "{lo:?}");
    // every strip is on screen, side by side
    let (a, b) = (rig.rect("strip-0"), rig.rect("strip-17"));
    assert!(b.x > a.x + 17.0 * 50.0 && b.x + b.width <= 1220.0, "{a:?} {b:?}");
}

#[test]
fn a_fader_drag_changes_the_gain_and_the_meter() {
    let mut rig = Rig::new();
    rig.settle();
    let before = rig.level(3);
    let r = rig.rect("fader-3");
    // drag the thumb (at 0 dB) to the bottom
    let thumb_y = r.y + (1.0 - mixer::db_pos(0.0)) * (r.height - 22.0) + 11.0;
    rig.drag((r.x + r.width / 2.0, thumb_y), (r.x + r.width / 2.0, r.y + r.height + 50.0));
    let node = rig.app.desk.tracks[3];
    assert_eq!(rig.app.desk.mixer.value(node, Param::Gain), Some(0.0));
    rig.settle();
    assert!(rig.level(3) < before - 30.0, "{before} -> {}", rig.level(3));
    let db = rig.app.win.ui.data("db3");
    assert_eq!(db.as_ref().and_then(|v| v.as_str()), Some("-inf"));
}

#[test]
fn mute_and_solo_buttons() {
    let mut rig = Rig::new();
    rig.settle();
    rig.click("mute-0");
    rig.settle();
    assert!(rig.level(0) <= -60.0, "muted kick still at {}", rig.level(0));
    assert_eq!(rig.app.desk.mixer.mute_solo(rig.app.desk.tracks[0]), Some((true, false)));
    // solo one pad: every other track goes quiet
    rig.click("solo-4");
    rig.settle();
    assert!(rig.level(4) > -40.0);
    for i in [3usize, 5, 8, 10] {
        assert!(rig.level(i) <= -60.0, "track {i} plays under solo: {}", rig.level(i));
    }
    let btn = rig.app.win.ui.find("solo-4").unwrap();
    assert!(rig.app.win.ui.has_class(btn, "on"));
    rig.click("solo-4");
    rig.settle();
    assert!(rig.level(5) > -60.0);
}

#[test]
fn a_pan_knob_moves_the_signal() {
    let mut rig = Rig::new();
    rig.settle();
    let (x, y) = rig.center("pan-3");
    // drag up a long way: hard right
    rig.drag((x, y), (x, y - 300.0));
    let node = rig.app.desk.tracks[3];
    assert_eq!(rig.app.desk.mixer.value(node, Param::Pan), Some(1.0));
    rig.settle();
    let [l, r] = rig.app.desk.meter_db(3);
    assert!(r > l + 30.0, "left {l} right {r}");
}
