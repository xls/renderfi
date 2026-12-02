//! The app in a window.
//!
//!   cargo run --release
//!
//! RF_TOOLS=1 adds the inspector (Ctrl+Shift+I) and the profiler
//! (Ctrl+Shift+P) with no code.

// region: main
use rf_app::{AppWindow, Flow};
use rf_platform as pf;

struct App(Option<AppWindow>);

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "My app".into(), width: 640, height: 360, app_id: "com.example.my-app".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        self.0 = Some(AppWindow::open(platform, &desc, my_app::ui(), None)?);
        Ok(())
    }

    /// One window event: input goes in, actions come out.
    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        for a in win.event(&event) {
            my_app::action(&mut win.ui, &a);
        }
        Flow::Continue
    }

    /// Update and draw, only when something changed or moves.
    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        win.draw();
        Flow::Continue
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.0.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App(None)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
// endregion
