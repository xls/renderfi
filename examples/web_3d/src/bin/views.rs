//! 3D views in a browser: six scenes of the built-in 3D pipeline
//! (`rf_render::scene3d`) drawn by WebGPU, each into a render target that
//! an `<image>` shows. The same program runs in a native window.
//!
//!   scripts/build_web.sh web-3d && python3 scripts/serve_web.py out/web/web-3d
//!   cargo run --release -p web-3d        # the native window
//!
//! scripts/test_web.sh draws the views with WebGPU and compares them with
//! rf-vulkan's picture (web/tests/scene3d.mjs, examples/reference.rs).

use rf_app::{AppWindow, Flow};
use rf_render::gpu::RenderTargets;
use rf_platform as pf;
use std::time::Duration;

struct App {
    window: Option<AppWindow>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let (width, height) = web_3d::SIZE;
        let desc = pf::WindowDesc { title: "renderfi 3D".into(), width, height, app_id: "renderfi.web-3d".into(), ..Default::default() };
        let mut window = AppWindow::open(platform, &desc, web_3d::ui(), None)?;
        // the scenes go to the GPU renderer once; the CPU renderer has no
        // render targets and shows the views empty
        if let Some(mut targets) = window.renderer.targets() {
            for (name, scene) in web_3d::scenes() {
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
