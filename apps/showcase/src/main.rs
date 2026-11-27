//! The showcase in a window: every CSS animation, transition and effect
//! of renderfi, with its CSS and markup in editors that apply as you type.
//!
//!   cargo run --release -p showcase
//!
//! Pick a demo at the left. The bar above the stage replays it, resets
//! the edits, slows or speeds the clock, multiplies the demo (stress) and
//! turns reduced motion on. The skin and its dark or light side are at the
//! top right. Ctrl+Shift+P shows the profiler, and in debug mode
//! (`RF_MODE=debug`) Ctrl+Shift+C picks an element for the inspector.
//! `RF_SHOW_FPS=1` adds the frame rate overlay of rf-app, `RF_DEMO=keyframes/spinner`
//! opens a demo at the start, `RF_SKIN` and `RF_SCHEME` choose the look,
//! `RF_SYSTEM_FONTS=0` keeps the installed fonts off (the emoji demo needs
//! them), `RF_RENDERER=cpu` forces the CPU renderer and `RF_AUTOCLOSE_MS`
//! closes the window after that time (for checks).

use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, WindowUi};
use rf_platform as pf;
use rf_widgets::skin::{Scheme, Skin};
use showcase::{Effect, Showcase};
use std::time::{Duration, Instant};

/// What the window shows: the `Ui` with the showcase around it.
struct App {
    ui: Ui,
    show: Showcase,
}

impl WindowUi for App {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        self.show.input(&mut self.ui, input)
    }
    fn after_update(&mut self) -> bool {
        self.show.frame(&mut self.ui)
    }
    fn timeout(&self) -> Option<Duration> {
        let wake = self.show.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)));
        // the frame rate line says "idle" once frames stopped
        [wake, self.show.idle_in(Instant::now())].into_iter().flatten().min()
    }
}

fn main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let mut ui = showcase::new_ui(None);
    rf_app::wake_on_assets(&mut ui, &platform);
    // colour emoji and other scripts (the text demos)
    if env("RF_SYSTEM_FONTS") != "0" {
        ui.enable_system_fonts();
    }
    let skin = match env("RF_SKIN").as_str() {
        "platform" => Skin::platform(),
        name => Skin::ALL.into_iter().find(|s| s.name() == name).unwrap_or_default(),
    };
    let scheme = if env("RF_SCHEME") == "light" { Scheme::Light } else { Scheme::Dark };
    // the system's reduced motion setting (AppWindow sets it too; the
    // switch shows it from the start)
    ui.set_reduced_motion(platform.appearance().reduced_motion);
    let mut show = showcase::load(&mut ui, skin, scheme);
    if let Some(i) = showcase::demos::find(&env("RF_DEMO")) {
        show.open(&mut ui, i);
    }
    // the developer tools: the profiler (Ctrl+Shift+P), the inspector and the editor
    let mut tools = rf_app::ToolHost::new(&mut ui).expect("tools");
    tools.set_app_name("showcase");

    let desc = pf::WindowDesc { title: "renderfi Showcase".into(), width: 1280, height: 820, app_id: "renderfi.showcase".into(), ..Default::default() };
    let mut win = AppWindow::open(&mut platform, &desc, App { ui, show }, None).expect("create window");
    println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
    let mut access = rf_app::accessibility(&platform, &desc.title);
    let auto_close = rf_app::auto_close();
    let started = Instant::now();

    'run: loop {
        let timeout = [win.timeout(), tools.timeout(&win.ui.ui), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        // (input that tools send goes through the app like the user's)
        for event in tools.events(&win.window, platform.wait_events(timeout)) {
            if tools.event(&mut win.ui.ui, &event) {
                // a tool's shortcut, its own window or input over it
                win.force |= event.window() == win.id();
                continue;
            }
            if let pf::Event::CloseRequested { window } = event
                && window == win.id()
            {
                break 'run;
            }
            win.ui.show.tick_clock(&mut win.ui.ui, Instant::now());
            let actions = win.event(&event);
            let App { ui, show } = &mut win.ui;
            show.take(ui, actions);
        }
        let actions = win.access_actions(&mut access);
        let App { ui, show } = &mut win.ui;
        show.take(ui, actions);
        for effect in show.take_effects() {
            match effect {
                Effect::Copy(text) => win.window.set_clipboard(&text),
                // the text comes back as Event::Clipboard; AppWindow gives it to the editor
                Effect::Paste => win.window.request_clipboard(),
                Effect::Profiler => {
                    let _ = tools.profiler.toggle(ui);
                    win.force = true;
                }
            }
        }
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        win.ui.show.tick_clock(&mut win.ui.ui, Instant::now());
        let drew = win.draw_profiled(&mut platform, &mut tools);
        if drew {
            let App { ui, show } = &mut win.ui;
            show.frame_drawn(ui, Instant::now());
        }
        win.update_access(&mut access, drew);
    }
}
