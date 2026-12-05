//! The device's tilt on the headless backend with its pretend motion
//! sensor: the window runs the sensor only while a style reads
//! `env(device-tilt-*)` and the window is shown, the readings reach the
//! styles, and an idle sensor costs no frame.

use renderfi::Ui;
use rf_app::AppWindow;
use rf_platform as pf;
use std::time::Duration;

/// One display frame of the virtual display: 100 Hz.
const FRAME: Duration = Duration::from_millis(10);

const SHEET: &str = "#bar { height: 10px; width: 100px }
#bar.tilted { width: calc(100px + env(device-tilt-y) / 1deg * 1px) }";

struct App {
    platform: pf::Platform,
    win: AppWindow,
}

impl App {
    fn open(sensor: bool) -> App {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("test", SHEET).unwrap();
        let root = ui.load_markup(r#"<box style="width: 100%; height: 100%; align-items: flex-start"><box id="bar"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        if sensor {
            platform.inject_device_tilt(Some([0.0, 0.0]));
        }
        let desc = pf::WindowDesc { width: 300, height: 100, ..Default::default() };
        let win = AppWindow::open(&mut platform, &desc, ui, None).unwrap();
        let mut app = App { platform, win };
        app.turn();
        app
    }

    fn frame(&mut self) -> bool {
        self.platform.advance_clock(FRAME);
        self.turn()
    }

    fn turn(&mut self) -> bool {
        let events = self.platform.wait_events(Some(Duration::ZERO));
        for e in &events {
            self.win.event(e);
        }
        self.win.draw()
    }

    fn bar_width(&self) -> f32 {
        let ui = &self.win.ui;
        ui.layout(ui.find("bar").unwrap()).unwrap().rect.width
    }

    fn set_tilted(&mut self, on: bool) {
        let bar = self.win.ui.find("bar").unwrap();
        self.win.ui.set_class(bar, "tilted", on).unwrap();
    }
}

#[test]
fn the_sensor_runs_only_while_a_style_reads_the_tilt() {
    let mut app = App::open(true);
    assert!(!app.platform.device_tilt_running(), "no reader: no sensor");
    app.set_tilted(true);
    app.frame();
    assert!(app.platform.device_tilt_running(), "a reader starts the sensor");
    // the first reading (the start pose) comes at once, the next ones
    // reach the style smoothed
    app.frame();
    assert_eq!(app.win.ui.device_tilt(), Some([0.0, 0.0]));
    app.platform.inject_device_tilt(Some([0.0, 25.0]));
    let mut drawn = 0;
    for _ in 0..100 {
        drawn += app.frame() as usize;
    }
    assert_eq!(app.bar_width(), 125.0);
    // smoothed over many frames, at most 30 new values a second
    assert!((5..=31).contains(&drawn), "{drawn} frames drawn in one second");
    // the same reading: no frame is drawn
    for _ in 0..10 {
        app.frame();
    }
    assert!(!app.frame(), "a still device costs no frame");
    // the window is hidden: the sensor stops; shown again: it runs
    let id = app.win.id();
    app.platform.inject(pf::Event::Lifecycle { window: id, change: pf::Lifecycle::Hidden });
    app.frame();
    assert!(!app.platform.device_tilt_running(), "hidden: no sensor");
    app.platform.inject(pf::Event::Lifecycle { window: id, change: pf::Lifecycle::Shown });
    app.frame();
    app.frame();
    assert!(app.platform.device_tilt_running());
    // the reader goes: the sensor stops
    app.set_tilted(false);
    app.frame();
    assert!(!app.platform.device_tilt_running(), "the last reader went");
    assert_eq!(app.bar_width(), 100.0);
}

#[test]
fn without_a_sensor_the_fallback_holds_and_nothing_runs() {
    let mut app = App::open(false);
    app.set_tilted(true);
    app.frame();
    assert!(!app.platform.device_tilt_running());
    assert_eq!(app.platform.device_tilt(), None);
    assert_eq!(app.bar_width(), 100.0, "0 without a sensor");
}

#[test]
fn a_closed_window_stops_the_sensor() {
    let mut app = App::open(true);
    app.set_tilted(true);
    app.frame();
    assert!(app.platform.device_tilt_running());
    let App { platform, win } = app;
    drop(win);
    assert!(!platform.device_tilt_running());
}
