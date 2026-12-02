//! The window loop of the code app, as an app for `rf_app::run`. `main.rs`
//! runs it on the window system; the tests run the same app on the
//! headless platform, so they test what the real loop does.

#[path = "../../../examples/code/demo.rs"]
pub mod demo;

// The files of examples/code, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::{Action, Ui};
use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use std::path::PathBuf;
use std::time::Duration;
use renderfi::time::Instant;

/// The parts of the running app, made in `init`.
struct Running {
    win: AppWindow<Ui>,
    demo: demo::Demo,
    access: rf_app::rf_access::Bridge,
    auto_close: Option<Duration>,
    started: Instant,
}

/// The app for `rf_app::run`: the sample project in the binary, or a
/// folder on disk with language servers.
pub struct App {
    folder: Option<PathBuf>,
    running: Option<Running>,
}

impl App {
    /// `folder`: the files of this folder; `None`: the sample project.
    pub fn new(folder: Option<PathBuf>) -> App {
        App { folder, running: None }
    }

    /// The window (after `init`).
    pub fn window(&mut self) -> &mut AppWindow<Ui> {
        &mut self.running().win
    }

    /// The app logic (after `init`).
    pub fn demo(&mut self) -> &mut demo::Demo {
        &mut self.running().demo
    }

    fn running(&mut self) -> &mut Running {
        self.running.as_mut().expect("init ran")
    }
}

impl Running {
    /// Give the actions to the app logic. Handling an action can make
    /// more (a tab that opens a file).
    fn take(&mut self, mut actions: Vec<Action>) {
        while !actions.is_empty() {
            // (copy and paste go through the window's clipboard by themselves)
            for a in &actions {
                self.demo.handle(&mut self.win.ui, a);
            }
            actions = self.win.ui.take_actions();
        }
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = Ui::new();
        rf_app::use_assets(&mut ui, platform, renderfi::BundleAssets::new(ASSETS));
        let demo = match &self.folder {
            Some(folder) => {
                let (config, problems) = rf_lsp::Config::load("renderfi-code", Some(folder));
                for p in problems {
                    eprintln!("{p}");
                }
                let mut demo = demo::load_folder(&mut ui, folder, config);
                let waker = platform.waker();
                demo.set_wake_callback(std::sync::Arc::new(move || waker.wake()));
                demo
            }
            None => {
                let mut demo = demo::load(&mut ui);
                demo.open(&mut ui, &format!("{}/src/main.rs", demo::PROJECT));
                demo
            }
        };
        // the developer tools: Ctrl+Shift+P profiler, Ctrl+Shift+I inspector
        rf_app::tools::install(&mut ui);
        let desc = pf::WindowDesc { title: "renderfi code".into(), width: 1200, height: 760, app_id: "renderfi.code".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let win = AppWindow::open(platform, &desc, ui, None)?;
        println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
        let access = rf_app::accessibility(platform, &desc.title);
        self.running = Some(Running { win, demo, access, auto_close: rf_app::auto_close(), started: Instant::now() });
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let r = self.running();
        if let pf::Event::CloseRequested { window } = event
            && window == r.win.id()
        {
            return Flow::Exit;
        }
        let mut actions = r.win.event(&event);
        actions.extend(r.win.access_actions(&mut r.access));
        r.take(actions);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let r = self.running();
        if r.auto_close.is_some_and(|after| r.started.elapsed() >= after) {
            return Flow::Exit;
        }
        let drew = r.win.draw();
        // files that arrived go into their editors, and the language
        // servers' answers into theirs (the next draw shows them)
        r.demo.after_update(&mut r.win.ui);
        // what that did (a tab to open, a server's edits)
        let actions = r.win.ui.take_actions();
        r.take(actions);
        r.win.update_access(&mut r.access, drew);
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        let r = self.running.as_ref()?;
        [r.win.timeout(), r.demo.timeout(), r.auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min()
    }
}
