//! The own windows of the inspector and of the profiler show their whole
//! picture: right after the window is made, and after it gets a new size
//! and scale. Once the inspector filled only its top 18 pixels and the
//! rest of its window stayed black (a class of its stylesheet that set
//! the height of a button also matched the root of its own window).

use renderfi::{Mode, Ui};
use rf_app::rf_tool::Mode as Place;
use rf_app::tools::{with_inspector, with_profiler};
use rf_app::{FrameClock, Renderer};
use rf_platform as pf;
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 400;

struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    clock: FrameClock,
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
        rf_app::tools::install(&mut ui);
        App { platform, renderer, window, ui, clock: FrameClock::unpaced() }
    }

    /// A few turns of the app's loop (the own windows draw at most 60
    /// times a second).
    fn turns(&mut self) {
        for _ in 0..4 {
            for e in self.platform.wait_events(Some(Duration::ZERO)) {
                self.clock.event(self.window.id(), &e);
            }
            if self.clock.begin(&mut self.window, &mut self.renderer, &mut self.ui) {
                let drew = self.ui.needs_render(W as f32, H as f32);
                if drew {
                    self.renderer.draw(&mut self.ui, &mut self.window, W, H, 1.0).unwrap();
                }
                self.clock.end(&mut self.window, &mut self.renderer, &self.ui, drew);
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
    with_inspector(&mut app.ui, |i, ui| {
        i.tool.tool.open(ui).unwrap();
        i.tool.tool.set_mode(ui, Place::Window).unwrap();
    });
    with_profiler(&mut app.ui, |p, ui| {
        p.tool.open(ui).unwrap();
        p.tool.set_mode(ui, Place::Window).unwrap();
    });
    app.turns();
    with_inspector(&mut app.ui, |i, _| assert_whole(i.window().expect("the inspector's window"), "inspector, new"));
    with_profiler(&mut app.ui, |p, _| assert_whole(p.window().expect("the profiler's window"), "profiler, new"));

    // a new size and a new scale (the window went to another monitor)
    let ids = [with_inspector(&mut app.ui, |i, _| i.window().unwrap().id()).unwrap(), with_profiler(&mut app.ui, |p, _| p.window().unwrap().id()).unwrap()];
    for (id, (w, h)) in ids.into_iter().zip([(380, 900), (900, 300)]) {
        app.platform.inject(pf::Event::Resized { window: id, width: w, height: h, scale: 1.5 });
    }
    app.turns();
    with_inspector(&mut app.ui, |i, _| {
        assert_whole(i.window().unwrap(), "inspector, resized");
        assert_eq!(i.window().unwrap().physical_size(), (570, 1350));
    });
    with_profiler(&mut app.ui, |p, _| assert_whole(p.window().unwrap(), "profiler, resized"));
}
