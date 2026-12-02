//! The issue list in a window, syncing with the fake server.
//!
//!   cargo run --release -p store-sync
//!
//! Add issues (a title with `!` is refused by the server, and the change is
//! undone), tick them, raise their priority, delete them. Tick "Offline":
//! changes wait in the outbox and go out when you untick it. A teammate
//! changes issues on the server now and then; the list follows. The data is
//! saved in `RF_STORE_DIR` (default: a folder in the temporary folder), so
//! it is there after a restart, with the changes that did not go out yet.

use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, Flow, WindowUi};
use rf_platform as pf;
use rf_widgets::Widgets;
use std::time::Duration;
use store_sync::Issues;

/// The window's content: the UI with the widgets and the app around it.
struct Stage {
    ui: Ui,
    widgets: Widgets,
    issues: Issues,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        self.widgets.input(&mut self.ui, input)
    }
    fn after_update(&mut self) -> bool {
        self.widgets.frame(&mut self.ui)
    }
    fn timeout(&self) -> Option<Duration> {
        self.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)))
    }
}

struct App(Option<AppWindow<Stage>>);

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = store_sync::ui();
        let widgets = store_sync::widgets(&mut ui);
        // an answer of the server wakes the loop
        let waker = platform.waker();
        let issues = Issues::with_server(&mut ui, Some(store_sync::data_dir()), move || waker.wake());
        let desc = pf::WindowDesc { title: "Issues (rf-store sync)".into(), width: 760, height: 560, app_id: "renderfi.store-sync".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        self.0 = Some(AppWindow::open(platform, &desc, Stage { ui, widgets, issues }, None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = win.event(&event);
        let Stage { ui, issues, .. } = &mut win.ui;
        issues.actions(ui, actions);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        let Stage { ui, issues, .. } = &mut win.ui;
        if issues.frame(ui) {
            win.force = true;
        }
        win.draw();
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        // the sync engine retries and refreshes on a clock
        let win = self.0.as_ref()?;
        Some(win.timeout().unwrap_or(Duration::from_millis(500)).min(Duration::from_millis(500)))
    }

    fn exit(&mut self, _platform: &mut pf::Platform) {
        if let Some(win) = &mut self.0 {
            let _ = win.ui.issues.store.flush();
        }
    }
}

fn main() {
    if let Err(e) = rf_app::run(App(None)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
