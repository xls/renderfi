//! The effects gallery (examples/effects) in a browser: glass that blurs
//! what is behind it, group opacity, blend modes, masks, a card that flips
//! in 3D, a coverflow carousel, a control that morphs, and styled boxes.
//! The key D shows two demos of the showcase instead (a cube in 3D, and
//! dashed, dotted and per-side borders). The same program runs in a
//! native window.
//!
//!   scripts/build_web.sh web-effects && python3 scripts/serve_web.py out/web/web-effects
//!   cargo run --release -p web-effects        # the native window
//!
//! scripts/test_web.sh draws its steps with WebGPU and compares them with
//! rf-vulkan's pictures (web/tests/effects.mjs, examples/web_effects_reference.rs).

use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use std::time::Duration;
use web_effects::{GalleryUi, demo};

struct App {
    window: Option<AppWindow<GalleryUi>>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let (width, height) = demo::SIZE;
        let desc = pf::WindowDesc { title: "renderfi Effects".into(), width: width as u32, height: height as u32, app_id: "renderfi.web-effects".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        self.window = Some(AppWindow::open(platform, &desc, GalleryUi::new(), None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        window.event(&event);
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
    if let Err(e) = rf_app::run(App { window: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
