//! The app's life on the headless backend: hidden windows draw nothing and
//! wake nobody, a shown window catches up with one frame, the env signals
//! follow, and window places and dock layouts come back on the next start.

use renderfi::Ui;
use rf_app::{AppWindow, SavedState, WindowPlacement};
use rf_platform as pf;
use rf_util::time::Instant;
use std::time::Duration;

/// One display frame of the virtual display: 100 Hz.
const FRAME: Duration = Duration::from_millis(10);

const SHEET: &str = ".spin { width: 20; height: 20; background-color: #ff8800; animation: turn 1000ms linear infinite }
@keyframes turn { from { opacity: 0.2 } to { opacity: 1 } }";

const MARKUP: &str = r#"<box style="width: 100%; height: 100%">
  <box class="spin"/>
  <text id="state">{env.visible ? "true" : "false"} {env.focused ? "true" : "false"} {env.online ? "true" : "false"}</text>
</box>"#;

struct App {
    platform: pf::Platform,
    win: AppWindow,
}

impl App {
    fn open() -> App {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("test", SHEET).unwrap();
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width: 300, height: 100, ..Default::default() };
        let win = AppWindow::open(&mut platform, &desc, ui, None).unwrap();
        let mut app = App { platform, win };
        app.turn();
        app
    }

    /// The display's next frame, then one turn of the loop. Returns (frame
    /// events seen, drew).
    fn frame(&mut self) -> (usize, bool) {
        self.platform.advance_clock(FRAME);
        self.turn()
    }

    fn turn(&mut self) -> (usize, bool) {
        let events = self.platform.wait_events(Some(Duration::ZERO));
        let frames = events.iter().filter(|e| matches!(e, pf::Event::Frame { .. })).count();
        for e in &events {
            self.win.event(e);
        }
        (frames, self.win.draw())
    }

    fn change(&mut self, window: pf::WindowId, change: pf::Lifecycle) {
        self.platform.inject(pf::Event::Lifecycle { window, change });
    }

    fn state_text(&self) -> String {
        let ui = &self.win.ui;
        ui.shown_text(ui.find("state").unwrap())
    }
}

#[test]
fn a_hidden_window_draws_nothing_and_wakes_nobody() {
    let mut app = App::open();
    let id = app.win.id();
    // the animation runs: a frame per display frame
    for _ in 0..3 {
        assert!(app.frame().1, "an animation draws every display frame");
    }
    assert_eq!(app.state_text(), "true true true");
    app.change(id, pf::Lifecycle::Hidden);
    let (_, drew) = app.frame();
    assert!(!drew);
    assert!(!app.win.is_shown());
    // the UI heard of it in that turn, without a frame
    assert_eq!(app.state_text(), "false true true");
    // hidden: many display frames go by, no frame is asked for or drawn,
    // and the loop has no reason to wake
    let mut frames = 0;
    for _ in 0..50 {
        let (f, drew) = app.frame();
        frames += f;
        assert!(!drew, "a hidden window drew");
    }
    assert_eq!(frames, 0, "a hidden window asked the display for frames");
    assert_eq!(app.win.timeout(), None, "a hidden window wakes the loop");
    let hidden_turns = app.win.life_stats().hidden_turns;
    assert!(hidden_turns >= 50);
    // shown again: one catch-up frame at once, then the animation goes on
    app.change(id, pf::Lifecycle::Shown);
    assert!(app.turn().1, "no catch-up frame");
    assert_eq!(app.state_text(), "true true true");
    assert_eq!(app.win.life_stats().shows, 1);
    assert!(app.frame().1);
}

#[test]
fn a_frozen_app_draws_nothing_until_it_resumes() {
    let mut app = App::open();
    app.change(pf::WindowId::APP, pf::Lifecycle::Freeze);
    assert!(!app.frame().1);
    for _ in 0..10 {
        assert_eq!(app.frame(), (0, false));
    }
    assert_eq!(app.state_text(), "false true true");
    app.change(pf::WindowId::APP, pf::Lifecycle::Resume);
    assert!(app.turn().1, "no catch-up frame after the wake");
    // a hidden window stays hidden when the app resumes
    let id = app.win.id();
    app.change(id, pf::Lifecycle::Hidden);
    app.change(pf::WindowId::APP, pf::Lifecycle::Freeze);
    app.change(pf::WindowId::APP, pf::Lifecycle::Resume);
    assert!(!app.frame().1);
    assert!(!app.win.is_shown());
}

#[test]
fn focus_and_the_network_reach_the_env_signals() {
    let mut app = App::open();
    let id = app.win.id();
    app.platform.inject(pf::Event::Focused { window: id, focused: false });
    app.change(pf::WindowId::APP, pf::Lifecycle::Offline);
    app.frame();
    assert_eq!(app.state_text(), "true false false");
    assert!(!app.platform.online());
    app.platform.inject(pf::Event::Focused { window: id, focused: true });
    app.change(pf::WindowId::APP, pf::Lifecycle::Online);
    app.frame();
    assert_eq!(app.state_text(), "true true true");
    assert!(app.platform.online());
}

#[test]
fn hiding_a_window_from_code_hides_it_for_the_ui_too() {
    let mut app = App::open();
    app.win.window.set_visible(false);
    assert!(!app.frame().1);
    assert_eq!(app.state_text(), "false true true");
    app.win.window.set_visible(true);
    assert!(app.turn().1);
}

#[test]
fn the_system_quit_can_be_refused_and_is_told_to_the_app() {
    let mut platform = pf::Platform::headless();
    platform.set_prevent_quit(true);
    assert!(platform.prevent_quit());
    assert!(!platform.inject_system_quit(), "a quit with unsaved work is refused");
    let events = platform.wait_events(Some(Duration::ZERO));
    assert_eq!(events, [pf::Event::Lifecycle { window: pf::WindowId::APP, change: pf::Lifecycle::QuitRequested }]);
    platform.set_prevent_quit(false);
    assert!(platform.inject_system_quit());
}

fn monitor(name: &str, x: i32, width: u32, primary: bool) -> pf::Monitor {
    pf::Monitor { name: name.into(), x, y: 0, width, height: 1080, logical_size: (width, 1080), scale: 1.0, primary }
}

#[test]
fn window_places_come_back_on_the_next_start() {
    let dir = std::env::temp_dir().join(format!("rf-app-lifecycle-{}", std::process::id()));
    let path = dir.join(rf_app::saved::FILE_NAME);
    let screens = vec![monitor("left", 0, 1920, true), monitor("right", 1920, 2560, false)];
    {
        // the first run: the window is moved to the right screen and resized
        let mut platform = pf::Platform::headless();
        platform.inject_monitors(screens.clone());
        let mut saved = SavedState::at(&path);
        saved.set_autosave(Some(rf_app::saved::AUTOSAVE_DELAY));
        let mut desc = pf::WindowDesc { width: 640, height: 480, ..Default::default() };
        assert!(saved.restore_window("main", &mut desc, &platform.monitors()).is_none());
        let mut window = platform.create_window(&desc).unwrap();
        window.set_position(2200, 100);
        window.set_size(1000, 700);
        for e in platform.wait_events(Some(Duration::ZERO)) {
            saved.observe("main", &window, &platform, &e);
        }
        // a maximized window keeps its normal size for later
        window.set_maximized(true);
        for e in platform.wait_events(Some(Duration::ZERO)) {
            saved.observe("main", &window, &platform, &e);
        }
        // the system asks the app to quit: with autosave the state is written at once
        platform.inject_system_quit();
        for e in platform.wait_events(Some(Duration::ZERO)) {
            saved.observe("main", &window, &platform, &e);
        }
        assert_eq!(saved.saves(), 1);
        assert!(!saved.is_dirty());
    }
    let p = SavedState::at(&path).window("main").unwrap();
    assert_eq!(p, WindowPlacement { width: 1000, height: 700, position: Some((2200, 100)), maximized: true, fullscreen: false, monitor: Some("right".into()) });
    {
        // the next run with both screens: the same place, maximized again
        let mut platform = pf::Platform::headless();
        platform.inject_monitors(screens.clone());
        let saved = SavedState::at(&path);
        let mut desc = pf::WindowDesc::default();
        let placement = saved.restore_window("main", &mut desc, &platform.monitors()).unwrap();
        assert_eq!((desc.width, desc.height, desc.position), (1000, 700, Some((2200, 100))));
        let mut window = platform.create_window(&desc).unwrap();
        SavedState::apply_window(&placement, &mut window);
        assert!(window.is_maximized());
        assert_eq!(window.position(), Some((2200, 100)));
    }
    {
        // the right screen was unplugged: the window opens on the left one
        let mut platform = pf::Platform::headless();
        platform.inject_monitors(screens[..1].to_vec());
        let saved = SavedState::at(&path);
        let mut desc = pf::WindowDesc::default();
        saved.restore_window("main", &mut desc, &platform.monitors()).unwrap();
        assert_eq!(desc.position, Some(((1920 - 1000) / 2, (1080 - 700) / 2)));
        let on_screen = platform.monitors().iter().any(|m| m.shows(desc.position.unwrap().0, desc.position.unwrap().1, desc.width, desc.height, desc.width));
        assert!(on_screen, "the whole window is on the screen that is left");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autosave_writes_once_after_a_burst_of_changes() {
    let mut platform = pf::Platform::headless();
    let mut saved = SavedState::in_memory();
    saved.set_autosave(Some(Duration::from_millis(500)));
    let mut window = platform.create_window(&pf::WindowDesc::default()).unwrap();
    let start = Instant::now();
    // a drag of the window's edge: many sizes in a row
    for w in 0..20 {
        window.set_size(800 + w * 10, 600);
        for e in platform.wait_events(Some(Duration::ZERO)) {
            saved.observe("main", &window, &platform, &e);
        }
    }
    assert!(saved.is_dirty());
    assert!(saved.timeout().is_some_and(|t| t <= Duration::from_millis(500)), "the loop wakes for the save");
    assert!(!saved.tick_at(start + Duration::from_millis(100)));
    assert!(saved.tick_at(Instant::now() + Duration::from_millis(600)));
    assert_eq!(saved.saves(), 1);
    assert_eq!(saved.window("main").unwrap().width, 990);
    // nothing changed: the loop has no reason to wake
    assert_eq!(saved.timeout(), None);
    // close: written at once
    window.set_size(700, 500);
    platform.inject(pf::Event::CloseRequested { window: window.id() });
    for e in platform.wait_events(Some(Duration::ZERO)) {
        saved.observe("main", &window, &platform, &e);
    }
    assert_eq!(saved.saves(), 2);
    assert_eq!(saved.window("main").unwrap().width, 700);
}

#[test]
fn dock_layouts_round_trip_through_the_saved_state() {
    use rf_widgets::dock::Dock;
    let dir = std::env::temp_dir().join(format!("rf-app-dock-{}", std::process::id()));
    let path = dir.join(rf_app::saved::FILE_NAME);
    let markup = r#"<dock id="dock">
      <dock-split>
        <dock-area size="200"><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
        <dock-area><dock-panel id="c" title="C"/><dock-panel id="d" title="D"/></dock-area>
      </dock-split>
    </dock>"#;
    let open = || {
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        let dock = Dock::attach(&mut ui, root).unwrap();
        ui.update(800.0, 600.0);
        (ui, dock)
    };
    let changed = {
        let (mut ui, mut dock) = open();
        // panels moved, a tab shown, one floating
        let (a, c, d) = (ui.find("a").unwrap(), ui.find("c").unwrap(), ui.find("d").unwrap());
        let right = dock.area_of(&ui, c).unwrap();
        dock.move_panel(&mut ui, a, right, rf_widgets::dock::Zone::Bottom).unwrap();
        dock.activate(&mut ui, d).unwrap();
        let b = ui.find("b").unwrap();
        dock.float_panel(&mut ui, b, renderfi::Rect::new(50.0, 60.0, 300.0, 200.0)).unwrap();
        ui.update(800.0, 600.0);
        let mut saved = SavedState::at(&path);
        saved.set_dock("main", &dock.save(&ui));
        saved.save().unwrap();
        dock.save(&ui)
    };
    assert_eq!(changed, "col([c,d]@1 [a]) float(50,60,300,200 [b])");
    let (mut ui, mut dock) = open();
    let saved = SavedState::at(&path);
    dock.restore(&mut ui, saved.dock("main").unwrap()).unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(dock.save(&ui), changed);
    let _ = std::fs::remove_dir_all(&dir);
}
