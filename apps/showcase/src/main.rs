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
//!
//! The same program runs in a browser (`scripts/build_web.sh showcase`,
//! docs/platforms/web.md): the loop is `rf_app::run`, which the page drives
//! there. A browser has no environment variables, so the defaults apply.

use renderfi::time::Instant;
use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, Flow, ToolHost, WindowUi};
use rf_platform as pf;
use rf_widgets::skin::{Scheme, Skin};
use showcase::{Effect, Showcase};
use std::time::Duration;

/// What the window shows: the `Ui` with the showcase around it.
struct Stage {
    ui: Ui,
    show: Showcase,
}

impl WindowUi for Stage {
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
        self.show.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)))
    }
}

/// The parts of the running app, made in `init`.
struct Running {
    win: AppWindow<Stage>,
    /// The developer tools: the profiler (Ctrl+Shift+P), the inspector and the editor.
    tools: ToolHost,
    access: rf_app::rf_access::Bridge,
    auto_close: Option<Duration>,
    started: Instant,
}

/// The app for `rf_app::run`: nothing until `init`.
struct App(Option<Running>);

impl App {
    fn running(&mut self) -> &mut Running {
        self.0.as_mut().expect("init ran")
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let mut ui = showcase::new_ui(None);
        rf_app::wake_on_assets(&mut ui, platform);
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
        let mut tools = ToolHost::new(&mut ui).expect("tools");
        tools.set_app_name("showcase");

        let desc = pf::WindowDesc { title: "renderfi Showcase".into(), width: 1280, height: 820, app_id: "renderfi.showcase".into(), ..Default::default() };
        let win = AppWindow::open(platform, &desc, Stage { ui, show }, None)?;
        println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
        let access = rf_app::accessibility(platform, &desc.title);
        self.0 = Some(Running { win, tools, access, auto_close: rf_app::auto_close(), started: Instant::now() });
        Ok(())
    }

    fn begin(&mut self, _platform: &mut pf::Platform, events: Vec<pf::Event>) -> Vec<pf::Event> {
        // (input that tools send goes through the app like the user's)
        let Running { win, tools, .. } = self.running();
        tools.events(&win.window, events)
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Running { win, tools, .. } = self.running();
        if tools.event(&mut win.ui.ui, &event) {
            // a tool's shortcut, its own window or input over it
            win.force |= event.window() == win.id();
            return Flow::Continue;
        }
        if let pf::Event::CloseRequested { window } = event
            && window == win.id()
        {
            return Flow::Exit;
        }
        win.ui.show.tick_clock(&mut win.ui.ui, Instant::now());
        let actions = win.event(&event);
        let Stage { ui, show } = &mut win.ui;
        show.take(ui, actions);
        Flow::Continue
    }

    fn frame(&mut self, platform: &mut pf::Platform) -> Flow {
        let Running { win, tools, access, auto_close, started } = self.running();
        let actions = win.access_actions(access);
        let Stage { ui, show } = &mut win.ui;
        show.take(ui, actions);
        for effect in show.take_effects() {
            match effect {
                Effect::Copy(text) => win.window.set_clipboard(&text),
                // the text comes back as Event::Clipboard; AppWindow gives it to the editor
                Effect::Paste => win.window.request_clipboard(),
                Effect::Profiler => {
                    // (the web build has no developer tools)
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = tools.profiler.toggle(ui);
                    win.force = true;
                }
            }
        }
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            return Flow::Exit;
        }
        win.ui.show.tick_clock(&mut win.ui.ui, Instant::now());
        let drew = win.draw_profiled(platform, tools);
        if drew {
            let Stage { ui, show } = &mut win.ui;
            show.frame_drawn(ui, Instant::now());
        }
        win.update_access(access, drew);
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        let Running { win, tools, auto_close, .. } = self.0.as_ref()?;
        [win.timeout(), tools.timeout(&win.ui.ui), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App(None)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
