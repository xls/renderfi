//! Hello world for the web: markup, CSS, a click. The smallest renderfi app
//! that runs in a browser, and the same program runs in a native window.
//!
//!   scripts/build_web.sh web-hello && python3 scripts/serve_web.py out/web/web-hello
//!   cargo run --release -p web-hello          # the native window
//!
//! A browser never lets a program wait, so there is no loop here: the app
//! is the parts of one turn (`rf_app::App`) and `rf_app::run` puts them
//! together, on every system (docs/platforms/web.md).

use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use std::time::Duration;
use web_hello::Hello;

struct App {
    hello: Hello,
    window: Option<AppWindow>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Hello renderfi".into(), width: 640, height: 400, app_id: "renderfi.web-hello".into(), ..Default::default() };
        self.window = Some(AppWindow::open(platform, &desc, Hello::ui(), None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = window.event(&event);
        self.hello.take(&mut window.ui, actions);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        if let Some(window) = &mut self.window {
            window.draw();
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App { hello: Hello::default(), window: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
