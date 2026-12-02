//! Hello world for the web: markup, CSS, a click. The smallest renderfi app
//! that runs in a browser, and the same program runs in a native window.
//!
//!   scripts/build_web.sh web-hello && python3 scripts/serve_web.py out/web/web-hello
//!   cargo run --release -p web-hello          # the native window
//!
//! Without the fonts in the program the build is half the size, and the
//! app fetches its one font from the page:
//!
//!   RF_WEB_NAME=web-hello-slim scripts/build_web.sh web-hello web-hello --no-default-features
//!
//! A browser never lets a program wait, so there is no loop here: the app
//! is the parts of one turn (`rf_app::App`) and `rf_app::run` puts them
//! together, on every system (docs/platforms/web.md).

use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use std::time::Duration;
use web_hello::Hello;

// region: app
struct App {
    hello: Hello,
    window: Option<AppWindow>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Hello renderfi".into(), width: 640, height: 400, app_id: "renderfi.web-hello".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        #[cfg_attr(feature = "bundled-fonts", allow(unused_mut))]
        let mut ui = Hello::ui();
        #[cfg(not(feature = "bundled-fonts"))]
        {
            // the font comes from the page (the web) or from the assets
            // folder of the repository (native); the loop wakes when it is there
            #[cfg(target_arch = "wasm32")]
            ui.set_assets(renderfi::HttpAssets::new());
            #[cfg(not(target_arch = "wasm32"))]
            ui.set_assets(renderfi::DirAssets::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")));
            rf_app::wake_on_assets(&mut ui, platform);
            Hello::load_font(&mut ui);
        }
        self.window = Some(AppWindow::open(platform, &desc, ui, None)?);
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
            // (a file that arrived shows in `asset_events` after the update of a draw)
            #[cfg(not(feature = "bundled-fonts"))]
            if Hello::take_files(&mut window.ui) {
                window.draw();
            }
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
// endregion
