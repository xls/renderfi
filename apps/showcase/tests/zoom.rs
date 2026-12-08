//! The showcase's zoom (the toolbar's - 100% + and Ctrl +, Ctrl -, Ctrl 0)
//! in its real window loop (`showcase::app::App`, `rf_app::turn`) on the
//! headless platform: the keys and the buttons change the window's zoom,
//! and the layout gets the window's width divided by it.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(8333);

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn new() -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.run(4);
        t
    }

    fn run(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn zoom(&mut self) -> f32 {
        self.app.window().zoom()
    }

    /// Ctrl and `c`, pressed and let go.
    fn ctrl(&mut self, c: char) {
        let window = self.app.window().id();
        let mods = pf::Modifiers { ctrl: true, ..Default::default() };
        for pressed in [true, false] {
            self.platform.inject(pf::Event::Key { window, key: pf::Key::Char(c), pressed, repeat: false, mods });
        }
        self.run(2);
    }

    /// A click on the middle of `id`, in window units (CSS px times the zoom).
    fn click(&mut self, id: &str) {
        let win = self.app.window();
        let ui = &win.ui.ui;
        let r = ui.screen_rect(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap();
        let (x, y) = win.to_window(r.x + r.width / 2.0, r.y + r.height / 2.0);
        let window = win.id();
        let mods = pf::Modifiers::default();
        self.platform.inject(pf::Event::PointerMoved { window, x, y });
        for pressed in [true, false] {
            self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods });
        }
        self.run(2);
    }

    /// The text the toolbar shows between - and +.
    fn shown_zoom(&mut self) -> String {
        let ui = &self.app.window().ui.ui;
        let text = *ui.select("#zoom-reset > text").unwrap().first().expect("the zoom's text");
        ui.shown_text(text)
    }

    /// The width of the window's root in CSS px.
    fn css_width(&mut self) -> f32 {
        let ui = &self.app.window().ui.ui;
        ui.screen_rect(ui.context().root().unwrap()).unwrap().width
    }
}

#[test]
fn the_ctrl_keys_zoom_the_window() {
    let mut t = T::new();
    let (width, _, _) = t.app.window().window.size();
    assert_eq!(t.zoom(), 1.0);
    assert_eq!(t.css_width(), width as f32);
    t.ctrl('=');
    assert_eq!(t.zoom(), 1.1);
    t.ctrl('+');
    assert_eq!(t.zoom(), 1.25);
    t.ctrl('+');
    assert_eq!(t.zoom(), 1.5);
    assert!((t.css_width() - width as f32 / 1.5).abs() < 0.01, "the layout is {} CSS px wide", t.css_width());
    assert_eq!(t.shown_zoom(), "150%");
    t.ctrl('-');
    assert_eq!(t.zoom(), 1.25);
    t.ctrl('0');
    assert_eq!(t.zoom(), 1.0);
    assert_eq!(t.css_width(), width as f32);
    // not past the browser's steps: 50 % to 200 %
    for _ in 0..12 {
        t.ctrl('-');
    }
    assert_eq!(t.zoom(), 0.5);
    assert_eq!(t.shown_zoom(), "50%");
}

#[test]
fn the_toolbar_buttons_zoom_the_window() {
    let mut t = T::new();
    t.click("zoom-in");
    assert_eq!(t.zoom(), 1.1);
    // (the buttons move with the zoom: the click finds them in window units)
    t.click("zoom-in");
    assert_eq!(t.zoom(), 1.25);
    t.click("zoom-out");
    t.click("zoom-out");
    t.click("zoom-out");
    assert_eq!(t.zoom(), 0.9);
    assert_eq!(t.shown_zoom(), "90%");
    t.click("zoom-reset");
    assert_eq!(t.zoom(), 1.0);
    assert_eq!(t.shown_zoom(), "100%");
}
