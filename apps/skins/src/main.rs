//! The skin gallery in a window: every widget of rf-widgets on one page
//! (examples/skins/skins.rfml, logic in examples/skins/demo.rs).
//!
//!   cargo run --release -p skins
//!
//! Pick a skin with the control at the top right, and its dark or light
//! side with the switch next to it. `RF_SKIN=harbor|liquid-glass|mono|slate|tokyo|default|platform`
//! and `RF_COLOR_SCHEME=dark|light` choose the start. `RF_SKIN_FILE=my.css` shows
//! a skin of your own from the asset folder (`RF_ASSETS_DIR`); it reloads
//! when the file changes. `RF_SYSTEM_FONTS=1` turns the installed fonts on,
//! so the font families a skin names apply. Esc quits. Ctrl+Shift+P shows
//! the profiler, Ctrl+Shift+I the inspector. `RF_RENDERER=cpu` forces the
//! CPU renderer; `RF_AUTOCLOSE_MS` closes the window after that time (for
//! checks).

#[path = "../../../examples/skins/demo.rs"]
mod demo;

// The files of examples/skins, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::{Action, Input, Key, Ui};
use rf_app::{AppWindow, WindowUi};
use rf_platform as pf;
use rf_widgets::skin::{self, Scheme, Skin};
use std::time::Duration;
use renderfi::time::Instant;

/// What the window shows: the UI with the gallery's widgets around it.
struct Stage {
    ui: Ui,
    gallery: demo::Gallery,
    /// Escape was pressed while no popup, dialog or field needed it.
    quit: bool,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    // (the gallery handles its actions itself)
    fn input(&mut self, input: Input) -> Vec<Action> {
        // Escape quits, unless a popup, a dialog or a field needs it
        let widgets = &self.gallery.widgets;
        let free = !widgets.popup_open() && widgets.open_dialogs().is_empty() && self.ui.editing().is_none();
        if free && matches!(input, Input::Key { key: Key::Escape, pressed: true, .. }) {
            self.quit = true;
            return Vec::new();
        }
        self.gallery.input(&mut self.ui, input);
        Vec::new()
    }
    // after the update: popups, tooltips and new widgets find their place
    fn after_update(&mut self) -> bool {
        self.gallery.frame(&mut self.ui)
    }
    // waiting tooltips
    fn timeout(&self) -> Option<Duration> {
        self.gallery.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)))
    }
}

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    pf::launch(app_main);
}

fn app_main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let mut ui = Ui::new();
    // examples/skins is in the binary (build.rs); RF_ASSETS_DIR reads it from disk
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    if rf_util::env::on("RF_SYSTEM_FONTS") {
        ui.enable_system_fonts();
    }
    let skin = match rf_util::env::choice("RF_SKIN") {
        Some("platform") => Skin::platform(),
        name => Skin::ALL.into_iter().find(|s| Some(s.name()) == name).unwrap_or_default(),
    };
    let scheme = if rf_util::env::choice("RF_COLOR_SCHEME") == Some("light") { Scheme::Light } else { Scheme::Dark };
    let gallery = demo::load(&mut ui, skin, scheme);
    if let Some(path) = rf_util::env::text("RF_SKIN_FILE")
        && let Err(e) = skin::set_file(&mut ui, &path)
    {
        eprintln!("skin file: {e}");
    }
    // the developer tools: the profiler, the inspector and the editor
    rf_app::tools::install(&mut ui);

    let desc = pf::WindowDesc { title: "renderfi Skins".into(), width: 1360, height: 860, app_id: "renderfi.skins".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
    let mut win = AppWindow::open(&mut platform, &desc, Stage { ui, gallery, quit: false }, None).expect("create window");
    println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
    // screen readers (Orca): off until one runs
    let mut access = rf_app::accessibility(&platform, &desc.title);
    let auto_close = rf_app::auto_close();
    let started = Instant::now();

    'run: loop {
        let timeout = [win.timeout(), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if let pf::Event::CloseRequested { window } = event
                && window == win.id()
            {
                break 'run;
            }
            win.event(&event);
        }
        if win.ui.quit {
            break;
        }
        // what a screen reader asked for
        let actions = win.access_actions(&mut access);
        let Stage { ui, gallery, .. } = &mut win.ui;
        gallery.actions(ui, actions);
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        let drew = win.draw();
        win.update_access(&mut access, drew);
    }
}
