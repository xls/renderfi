//! The web parity page in a window.
//!
//!   cargo run --release -p web-parity
//!   scripts/build_web.sh web-parity && python3 scripts/serve_web.py out/web/web-parity
//!
//! Open `apps/web-parity/page/index.html` in Chrome next to it: the app
//! loads exactly that file and `style.css`. Make the window narrow to see
//! the phone layout. `RF_ASSETS_DIR=apps/web-parity/page` reads the files
//! from disk, so an edit needs no new build.

use rf_app::{AppWindow, Flow};
use rf_platform as pf;

struct App(Option<AppWindow>);

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "renderfi web parity".into(), width: 900, height: 900, app_id: "renderfi.web-parity".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut ui = web_parity::ui();
        rf_app::wake_on_assets(&mut ui, platform);
        self.0 = Some(AppWindow::open(platform, &desc, ui, None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        for a in win.event(&event) {
            web_parity::action(&mut win.ui, &a);
        }
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        win.draw();
        for w in win.ui.take_warnings() {
            eprintln!("warning: {w}");
        }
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
