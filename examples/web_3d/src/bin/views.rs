//! The test app of the built-in 3D pipeline: six scenes
//! (`web_3d::pipeline`) drawn by WebGPU, each into a render target that an
//! `<image>` shows. The same program runs in a native window. (The demo of
//! the web site is the other program of this package, `web-3d`.)
//!
//!   scripts/build_web.sh web-3d web-3d-views
//!   cargo run --release -p web-3d --bin web-3d-views   # the native window
//!
//! scripts/test_web.sh draws the views with WebGPU and compares them with
//! rf-vulkan's picture (web/tests/scene3d.mjs, examples/web_3d_reference.rs).

use rf_app::{AppWindow, Flow};
use rf_render::gpu::RenderTargets;
use rf_platform as pf;
use std::time::Duration;

struct App {
    window: Option<AppWindow>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let (width, height) = web_3d::pipeline::SIZE;
        let desc = pf::WindowDesc { title: "renderfi 3D views".into(), width, height, app_id: "renderfi.web-3d-views".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut window = AppWindow::open(platform, &desc, web_3d::pipeline::ui(), None)?;
        // the scenes go to the GPU renderer once; the CPU renderer has no
        // render targets and shows the views empty
        if let Some(mut targets) = window.renderer.targets() {
            for (name, scene) in web_3d::pipeline::scenes() {
                targets.set_target_scene(name, scene);
            }
        }
        self.window = Some(window);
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
