//! The profiler in its own window (`rf_app::ProfilerHost`), on the headless
//! backend: the window comes and goes as the viewer moves, closing it
//! closes the viewer, its size and place come back, and none of its work
//! is on the app's lane.

use renderfi::Ui;
use rf_app::{ProfilerHost, Renderer};
use rf_platform as pf;
use rf_profiler::{Mode, Options};
use rf_trace::LaneKind;
use std::sync::Mutex;

/// Tracing is one switch for the process: the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

const W: u32 = 640;
const H: u32 = 400;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    host: ProfilerHost,
    clock: f64,
    /// Frames the app drew.
    drawn: u32,
}

impl App {
    fn new(mode: Mode) -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let root = ui.load_markup(r#"<box id="app" style="background-color: #204060"><text id="t">frame</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let options = Options { background: false, open_at_start: true, mode, ..Options::default() };
        let mut host = ProfilerHost::with_options(&mut ui, options).unwrap();
        host.window_desc.position = Some((40, 30));
        App { platform, renderer, window, ui, host, clock: 0.0, drawn: 0 }
    }

    /// One turn of an app's loop: events (the profiler first), some work,
    /// the profiler's frame, and a picture of the app when it changed.
    fn turn(&mut self, work: bool) -> Vec<pf::Event> {
        let mut left = Vec::new();
        for e in self.platform.wait_events(Some(std::time::Duration::ZERO)) {
            if !self.host.event(&mut self.ui, &e) {
                left.push(e);
            }
        }
        if work {
            rf_trace::zone!("app.work");
            let t = self.ui.find("t").unwrap();
            self.ui.set(t, "text", format!("frame {}", self.drawn)).unwrap();
        }
        self.clock += 0.2; // the live view refreshes ten times a second
        self.ui.set_time(self.clock);
        let changed = self.host.frame(&mut self.platform, &self.renderer, &mut self.ui);
        if changed || self.ui.needs_render(W as f32, H as f32) {
            self.host.draw(&mut self.renderer, &mut self.ui, &mut self.window, W, H, 1.0).unwrap();
            self.drawn += 1;
        }
        left
    }
}

impl Drop for App {
    fn drop(&mut self) {
        rf_trace::set_enabled(false);
    }
}

#[test]
fn the_own_window_comes_and_goes_with_the_viewer_and_remembers_its_place() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(Mode::Window);
    app.turn(true);
    // RF_PROFILE=window (here: Options::mode) opens it in its own window
    assert!(app.host.profiler.is_open() && app.host.profiler.mode() == Mode::Window);
    let id = app.host.window().expect("the profiler's window").id();
    assert_ne!(id, app.window.id());
    assert_eq!(app.host.window().unwrap().position(), Some((40, 30)));
    for _ in 0..4 {
        app.turn(true);
    }
    let (pixels, w, h) = app.host.window().unwrap().last_frame().expect("the profiler's window was drawn");
    assert_eq!((w, h), (1200, 720));
    assert!(pixels.iter().any(|&p| p != pixels[0]), "the viewer is in the picture");
    let frames = app.host.profiler.bars().len();
    assert!(frames >= 3, "{frames} frames gathered");

    // a new size, then back over the app: the window goes, the capture stays
    app.platform.inject(pf::Event::Resized { window: id, width: 900, height: 500, scale: 1.0 });
    app.turn(true);
    let first = app.host.profiler.capture().frames.front().copied();
    app.host.profiler.set_mode(&mut app.ui, Mode::Overlay).unwrap();
    app.turn(true);
    assert!(app.host.window().is_none() && app.host.profiler.is_open() && app.host.profiler.mode() == Mode::Overlay);
    assert_eq!(app.host.profiler.capture().frames.front().copied(), first, "the capture was kept");
    assert!(app.host.profiler.bars().len() >= frames);
    // and into its own window again: the size it had
    app.host.profiler.set_mode(&mut app.ui, Mode::Window).unwrap();
    app.turn(true);
    let window = app.host.window().expect("open again");
    assert_eq!(window.size().0, 900);
    assert_eq!(window.size().1, 500);
    assert_eq!(app.host.profiler.capture().frames.front().copied(), first);

    // closing the window closes the viewer, not the app
    let id = window.id();
    app.platform.inject(pf::Event::CloseRequested { window: id });
    let left = app.turn(true);
    assert!(left.iter().all(|e| e.window() != id), "the app never sees the profiler window's events");
    assert!(!app.host.profiler.is_open() && app.host.window().is_none());
    // the shortcut opens it where it was: its own window
    let hotkey = pf::Event::Key { window: app.window.id(), key: pf::Key::Char('P'), pressed: true, repeat: false, mods: pf::Modifiers { ctrl: true, shift: true, ..Default::default() } };
    app.platform.inject(hotkey);
    app.turn(true);
    assert!(app.host.profiler.is_open() && app.host.window().is_some());
    // and in that window the shortcut hides it again
    let id = app.host.window().unwrap().id();
    app.platform.inject(pf::Event::Key { window: id, key: pf::Key::Char('P'), pressed: true, repeat: false, mods: pf::Modifiers { ctrl: true, shift: true, ..Default::default() } });
    app.turn(true);
    app.turn(true);
    assert!(!app.host.profiler.is_open() && app.host.window().is_none());
}

#[test]
fn the_detach_and_attach_buttons_move_the_viewer() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(Mode::Overlay);
    app.turn(true);
    assert!(app.host.profiler.is_open() && app.host.profiler.mode() == Mode::Overlay && app.host.window().is_none());
    let click = |name: &str| renderfi::Action { name: format!("rf-profiler:{name}").into(), event: "click", ..renderfi::Action::default() };
    assert!(app.host.profiler.handle(&mut app.ui, &click("detach")));
    let drawn = app.drawn;
    app.turn(false);
    assert!(app.host.profiler.mode() == Mode::Window && app.host.window().is_some());
    assert_eq!(app.drawn, drawn + 1, "the app draws once more: the overlay is gone");
    let (state, _) = app.host.profiler.state_text(&app.ui);
    assert_eq!(state, "live");
    // in its own window, the viewer's changes never make the app draw
    let drawn = app.drawn;
    for _ in 0..5 {
        app.turn(false);
    }
    assert_eq!(app.drawn, drawn, "an idle app stays idle");
    assert!(app.host.profiler.handle(&mut app.ui, &click("detach")), "Attach");
    app.turn(false);
    assert!(app.host.profiler.mode() == Mode::Overlay && app.host.window().is_none() && app.host.profiler.is_open());
    assert_eq!(app.host.profiler.take_request(), None, "it came from over the app");
}

#[test]
fn in_its_own_window_none_of_the_viewers_work_is_on_the_apps_lane() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    rf_trace::set_thread_name("app-main");
    let mut app = App::new(Mode::Window);
    for _ in 0..12 {
        app.turn(true);
        // the own window draws at most 60 times a second
        std::thread::sleep(std::time::Duration::from_millis(17));
    }
    app.host.profiler.set_paused(true);
    let c = app.host.profiler.capture();
    let main = c.threads.iter().find(|t| t.name == "app-main").expect("the app's lane");
    let tool = c.threads.iter().find(|t| t.kind == LaneKind::Tool).expect("the profiler's lane");
    let zones = |t: &rf_trace::Thread, name: &str| t.rows.iter().flatten().filter(|z| c.name(z.name) == name).copied().collect::<Vec<_>>();
    let windows = zones(tool, "profiler.window");
    assert!(windows.len() >= 3, "the own window was drawn: {} times", windows.len());
    // the window's work: its layout (made before it knows that it draws) and its drawing
    let work: Vec<_> = windows.iter().chain(&zones(tool, "profiler.layout")).copied().collect();
    // its style, layout and drawing are on the profiler's lane
    for name in ["ui.update", "ui.layout", "ui.display_list", "cpu.render"] {
        assert!(work.iter().any(|w| zones(tool, name).iter().any(|z| z.start >= w.start && z.end <= w.end)), "the window's {name} is on the profiler's lane");
    }
    // and nothing of the app's lane runs meanwhile
    for w in &work {
        let inside: Vec<&str> = main.rows.iter().flatten().filter(|z| z.start < w.end && z.end > w.start).map(|z| c.name(z.name)).collect();
        assert!(inside.is_empty(), "app zones during the profiler window's work: {inside:?}");
    }
    assert!(main.rows.iter().flatten().all(|z| !c.name(z.name).starts_with("profiler")), "no profiler zone on the app's lane");
    assert!(!zones(main, "app.work").is_empty());
    // the frame bars are the app's own time
    let bars = app.host.profiler.bars();
    let longest = windows.iter().map(|w| w.duration()).max().unwrap();
    assert!(bars.iter().all(|f| f.gpu == 0), "the CPU renderer has no GPU time");
    assert!(!bars.is_empty() && longest > 0);
}
