//! The 3D demo of www.renderfi.com: a product viewer (see `lib.rs`). The
//! same program runs in a browser (WebGPU) and in a native window.
//!
//!   scripts/build_web.sh web-3d && python3 scripts/serve_web.py out/web/web-3d
//!   cargo run --release -p web-3d        # the native window

use rf_app::{AppWindow, Flow};
use rf_render::gpu::RenderTargets;
use rf_platform as pf;
use renderfi::time::Instant;
use std::time::Duration;
use web_3d::{TARGET, Viewer};

struct App {
    window: Option<AppWindow<Viewer>>,
    /// A new 3D picture waits for its frame (for the readout).
    picture: bool,
}

impl App {
    /// Give the renderer a new 3D picture when the old one is out of date:
    /// the camera moved, the user picked something, or the canvas has a new
    /// size in device pixels (a resize, a new display scale). True when
    /// it gave one.
    fn update_picture(&mut self) -> bool {
        let Some(w) = &mut self.window else { return false };
        let scale = w.window.scale();
        if w.ui.ui.layout(w.ui.stage()).is_none() {
            // the first frame: lay the page out now, so that frame shows the shape
            let (pw, ph) = w.window.physical_size();
            w.ui.ui.update(pw as f32 / scale, ph as f32 / scale);
        }
        let Some((_, _, scene)) = w.ui.take_scene(scale) else { return false };
        let Some(mut targets) = w.renderer.targets() else { return false };
        targets.set_target_scene(TARGET, scene);
        w.force = true;
        self.picture = true;
        true
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let (width, height) = web_3d::SIZE;
        let desc = pf::WindowDesc { title: "renderfi Product viewer".into(), width, height, app_id: "renderfi.web-3d".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let window = AppWindow::open(platform, &desc, Viewer::new(), None)?;
        if !window.renderer.is_gpu() {
            eprintln!("web-3d: no GPU renderer: the 3D view stays empty");
        }
        self.window = Some(window);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        // (the viewer takes its actions itself: WindowUi::input)
        window.event(&event);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        // input since the last turn: its picture goes into this frame
        self.update_picture();
        let Some(w) = &mut self.window else { return Flow::Exit };
        let start = Instant::now();
        if w.draw() && std::mem::take(&mut self.picture) {
            w.ui.note_frame(start.elapsed());
        }
        // The frame's update moved the camera (the turntable) or gave the
        // canvas its first layout or a new size: the next picture is made
        // now. A running turntable gets its next frame from the display;
        // else ask for one, once (a frame that waits for the display is
        // woken by it).
        if self.update_picture()
            && let Some(w) = &mut self.window
            && !w.ui.ui.is_animating()
        {
            w.window.request_redraw();
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App { window: None, picture: false }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
