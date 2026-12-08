//! The window loop of the showcase, as an app for `rf_app::run`. `main.rs`
//! runs it on the window system; the tests and the pointer bench run the
//! same app on the headless platform, so they measure what the real loop
//! does for each event and each frame.

use renderfi::time::Instant;
use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, Flow, WindowUi};
use rf_platform as pf;
use rf_widgets::skin::{Scheme, Skin};
use crate::{self as showcase, Effect, Showcase};
use std::time::Duration;

/// What the window shows: the `Ui` with the showcase around it.
pub struct Stage {
    pub ui: Ui,
    pub show: Showcase,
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
        let wake = self.show.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)));
        // the frame rate line says "idle" once frames stopped
        [wake, self.show.idle_in(Instant::now())].into_iter().flatten().min()
    }
}

/// The parts of the running app, made in `init`.
struct Running {
    win: AppWindow<Stage>,
    access: rf_app::rf_access::Bridge,
    auto_close: Option<Duration>,
    started: Instant,
}

/// The app for `rf_app::run`: nothing until `init`.
#[derive(Default)]
pub struct App(Option<Running>);

impl App {
    pub fn new() -> App {
        App(None)
    }

    /// The window with the showcase in it (after `init`).
    pub fn window(&mut self) -> &mut AppWindow<Stage> {
        &mut self.running().win
    }

    fn running(&mut self) -> &mut Running {
        self.0.as_mut().expect("init ran")
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = showcase::new_ui(None);
        rf_app::wake_on_assets(&mut ui, platform);
        // colour emoji and other scripts (the text demos)
        if rf_util::env::flag("RF_SYSTEM_FONTS") != Some(false) {
            ui.enable_system_fonts();
        }
        let skin = match rf_util::env::choice("RF_SKIN") {
            Some(name) if showcase::skin_named(name).is_some() => name.to_string(),
            _ => Skin::default().name().to_string(),
        };
        let scheme = if rf_util::env::choice("RF_COLOR_SCHEME") == Some("light") { Scheme::Light } else { Scheme::Dark };
        // the system's reduced motion setting (AppWindow sets it too; the
        // switch shows it from the start)
        ui.set_reduced_motion(platform.appearance().reduced_motion);
        let mut show = showcase::load_named(&mut ui, &skin, scheme);
        // the window's place and the dock layouts of the last run (not in
        // tests: a headless platform keeps them in memory only)
        let mut saved = if platform.backend() == pf::Backend::Headless { rf_app::SavedState::in_memory() } else { rf_app::SavedState::open("renderfi-showcase") };
        saved.set_autosave(Some(rf_app::saved::AUTOSAVE_DELAY));
        let mut desc = pf::WindowDesc { title: "renderfi Showcase".into(), width: 1280, height: 820, app_id: "renderfi.showcase".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let placement = saved.restore_window("main", &mut desc, &platform.monitors());
        show.remember(saved);
        // the AutoFill demo keeps what the user sent in the system's
        // secret store (not in tests: a headless platform keeps it in memory)
        if platform.backend() != pf::Backend::Headless {
            show.use_system_store();
        }
        if let Some(i) = showcase::demos::find(&start_demo()) {
            show.open(&mut ui, i);
        }
        // the developer tools: the profiler (Ctrl+Shift+P), the inspector and the editor
        rf_app::tools::install(&mut ui);
        rf_app::tools::set_app_name(&mut ui, "showcase");

        let mut win = AppWindow::open(platform, &desc, Stage { ui, show }, None)?;
        // the zoom of the last run (Ctrl +, Ctrl -)
        let zoom = win.ui.show.saved().and_then(|s| s.get("zoom")?.parse::<f32>().ok());
        if let Some(zoom) = zoom {
            let Stage { ui, show } = &mut win.ui;
            show.set_zoom(ui, zoom);
            let zoom = show.zoom();
            win.set_zoom(zoom);
        }
        if let Some(p) = &placement {
            rf_app::SavedState::apply_window(p, &mut win.window);
        }
        println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
        let access = rf_app::accessibility(platform, &desc.title);
        self.0 = Some(Running { win, access, auto_close: rf_app::auto_close(), started: Instant::now() });
        Ok(())
    }

    fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Running { win, .. } = self.running();
        // the window's place and size, written on a close or a quit request
        if let Some(saved) = win.ui.show.saved() {
            saved.observe("main", &win.window, platform, &event);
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
        let Running { win, access, auto_close, started } = self.running();
        let actions = win.access_actions(access);
        let Stage { ui, show } = &mut win.ui;
        show.take(ui, actions);
        let mut zoom_to = None;
        for effect in show.take_effects() {
            match effect {
                Effect::Profiler => {
                    // (the web build has no developer tools)
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = rf_app::tools::with_profiler(ui, |p, ui| p.tool.toggle(ui));
                    win.force = true;
                }
                Effect::Inspector => {
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = rf_app::tools::with_inspector(ui, |i, ui| i.tool.tool.toggle(ui));
                    win.force = true;
                }
                Effect::Haptic => {
                    platform.haptic(pf::Haptic::Selection);
                }
                Effect::Zoom(zoom) => zoom_to = Some(zoom),
            }
        }
        // region: zoom-effect
        // the window's content larger or smaller (the toolbar's - 100% +
        // and the Ctrl keys): layout, text and input follow. The zoom is
        // kept for the next start, next to the window's place.
        if let Some(zoom) = zoom_to {
            win.set_zoom(zoom);
            if let Some(saved) = win.ui.show.saved() {
                saved.set("zoom", &zoom.to_string());
            }
        }
        // endregion
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            return Flow::Exit;
        }
        win.ui.show.tick_clock(&mut win.ui.ui, Instant::now());
        // a changed dock layout or window size is written a moment later
        if let Some(saved) = win.ui.show.saved() {
            saved.tick();
        }
        let drew = win.draw();
        // (the rate counts the frames the display got)
        if drew && win.presented() {
            let Stage { ui, show } = &mut win.ui;
            show.frame_drawn(ui, Instant::now());
        }
        win.update_access(access, drew);
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        let Running { win, auto_close, .. } = self.0.as_ref()?;
        let save = win.ui.show.saved_timeout();
        [win.timeout(), auto_close.map(|_| Duration::from_millis(50)), save].into_iter().flatten().min()
    }
}

/// The demo to open at the start: `SHOWCASE_DEMO` natively, the query
/// `?demo=` of the page's address in a browser (`?demo=text/math`).
/// Empty: the first demo.
fn start_demo() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        rf_router::Location::parse(&rf_router::web::location().1).query_value("demo").unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("SHOWCASE_DEMO").unwrap_or_default()
    }
}
