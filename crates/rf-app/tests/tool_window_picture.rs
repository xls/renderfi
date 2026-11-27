//! The own windows of the inspector and of the profiler show their whole
//! picture: right after the window is made, and after it gets a new size
//! and scale. Once the inspector filled only its top 18 pixels and the
//! rest of its window stayed black (a class of its stylesheet that set
//! the height of a button also matched the root of its own window).

use renderfi::{Mode, Ui};
use rf_app::rf_tool::Mode as Place;
use rf_app::{Renderer, ToolHost};
use rf_platform as pf;
use rf_profiler::Options;
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 400;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    tools: ToolHost,
}

impl App {
    fn new() -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        ui.set_mode(Mode::Debug);
        let root = ui.load_markup(r#"<box id="app" style="background-color: #204060"><text>app</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let tools = ToolHost::with_options(&mut ui, Options { background: false, ..Options::default() }).unwrap();
        App { platform, renderer, window, ui, tools }
    }

    /// A few turns of the app's loop (the own windows draw at most 60
    /// times a second).
    fn turns(&mut self) {
        for _ in 0..4 {
            for e in self.platform.wait_events(Some(Duration::ZERO)) {
                self.tools.event(&mut self.ui, &e);
            }
            let changed = self.tools.frame(&mut self.platform, &self.renderer, &mut self.ui);
            if changed || self.ui.needs_render(W as f32, H as f32) {
                self.tools.draw(&mut self.renderer, &mut self.ui, &mut self.window, W, H, 1.0).unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The picture of a tool's window covers all of it: it has the window's
/// size, and no row is only the clear color (black) that is left where
/// nothing was drawn.
fn assert_whole(window: &pf::Window, what: &str) {
    let (pixels, w, h) = window.last_frame().unwrap_or_else(|| panic!("{what}: no picture"));
    assert_eq!((w, h), window.physical_size(), "{what}: the picture has the window's size");
    let black = (0..h).filter(|y| pixels[(y * w) as usize..((y + 1) * w) as usize].iter().all(|p| p & 0x00FF_FFFF == 0)).collect::<Vec<_>>();
    assert!(black.is_empty(), "{what}: {} of {h} rows are not drawn, from row {}", black.len(), black[0]);
}

#[test]
fn the_own_windows_of_the_tools_show_their_whole_picture() {
    let mut app = App::new();
    app.tools.inspector.open(&mut app.ui).unwrap();
    app.tools.inspector.set_mode(&mut app.ui, Place::Window).unwrap();
    app.tools.profiler.open(&mut app.ui).unwrap();
    app.tools.profiler.set_mode(&mut app.ui, Place::Window).unwrap();
    app.turns();
    assert_whole(app.tools.inspector_window().expect("the inspector's window"), "inspector, new");
    assert_whole(app.tools.window().expect("the profiler's window"), "profiler, new");

    // a new size and a new scale (the window went to another monitor)
    let ids = [app.tools.inspector_window().unwrap().id(), app.tools.window().unwrap().id()];
    for (id, (w, h)) in ids.into_iter().zip([(380, 900), (900, 300)]) {
        app.platform.inject(pf::Event::Resized { window: id, width: w, height: h, scale: 1.5 });
    }
    app.turns();
    assert_whole(app.tools.inspector_window().unwrap(), "inspector, resized");
    assert_whole(app.tools.window().unwrap(), "profiler, resized");
    assert_eq!(app.tools.inspector_window().unwrap().physical_size(), (570, 1350));
}
