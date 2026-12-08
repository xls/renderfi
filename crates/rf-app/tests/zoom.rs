//! The zoom of a window's content (`AppWindow::set_zoom`), as a browser's
//! zoom, on the headless backend: the layout gets the window's size in CSS
//! px divided by the zoom (`@media (width)` sees it), the frame is drawn at
//! the window's scale times the zoom (text is rasterized at that scale, not
//! stretched), pointer positions and the input method's caret are
//! converted, and the content at the top of a scroll container stays there.

use renderfi::{Input, Ui};
use rf_app::{AppWindow, WindowUi, zoom};
use rf_platform as pf;
use std::time::Duration;

/// One display frame of the virtual display: 100 Hz.
const FRAME: Duration = Duration::from_millis(10);

const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

/// The UI with the names of the actions it made.
struct Stage {
    ui: Ui,
    seen: Vec<String>,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        for a in self.ui.input(input) {
            self.seen.push(a.name.to_string());
        }
        Vec::new()
    }
}

use renderfi::Action;

struct App {
    platform: pf::Platform,
    win: AppWindow<Stage>,
}

impl App {
    /// A window of `width x height` window units at `scale` device pixels
    /// each, with `markup` and `sheet`.
    fn open(markup: &str, sheet: &str, (width, height): (u32, u32), scale: f32) -> App {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("test", sheet).unwrap();
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width, height, ..Default::default() };
        let win = AppWindow::open(&mut platform, &desc, Stage { ui, seen: Vec::new() }, None).unwrap();
        let mut app = App { platform, win };
        if scale != 1.0 {
            let window = app.win.id();
            app.platform.inject(pf::Event::Resized { window, width, height, scale });
        }
        app.frames(3);
        app
    }

    /// `n` turns of the loop, each after a display frame.
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(FRAME);
            for e in self.platform.wait_events(Some(Duration::ZERO)) {
                self.win.event(&e);
            }
            self.win.draw();
        }
    }

    fn rect(&self, id: &str) -> renderfi::Rect {
        let ui = &self.win.ui.ui;
        ui.screen_rect(ui.find(id).unwrap()).unwrap()
    }

    fn color(&self, id: &str) -> renderfi::Value {
        let ui = &self.win.ui.ui;
        ui.computed(ui.find(id).unwrap(), "background-color").unwrap()
    }

    /// A press and a release at (x, y) in window units.
    fn tap(&mut self, x: f32, y: f32) {
        let window = self.win.id();
        self.platform.inject(pf::Event::PointerMoved { window, x, y });
        for pressed in [true, false] {
            self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE });
        }
        self.frames(2);
    }
}

const BOXES: &str = r#"<box id="root" style="width: 100%; height: 100%; flex-direction: row">
  <box id="a" on-click="a" style="width: 100; height: 100; flex-shrink: 0"/>
  <box id="b" on-click="b" style="width: 100; height: 100; flex-shrink: 0"/>
  <box id="c" on-click="c" style="width: 100; height: 100; flex-shrink: 0"/>
</box>"#;

const WIDE: &str = "#a { background-color: #00ff00 } @media (max-width: 250px) { #a { background-color: #ff0000 } }";

#[test]
fn at_150_percent_the_layout_is_the_window_divided_by_the_zoom() {
    // 400 x 300 window units at scale 2: 800 x 600 device pixels
    let mut app = App::open(BOXES, WIDE, (400, 300), 2.0);
    assert_eq!(app.win.window.physical_size(), (800, 600));
    assert_eq!(app.rect("root").width, 400.0);
    assert_eq!(app.color("a"), renderfi::Value::Color(0xff00ff00));
    app.win.set_zoom(1.5);
    app.frames(2);
    assert_eq!(app.win.zoom(), 1.5);
    assert_eq!(app.win.css_scale(), 3.0);
    // the device width over (scale * zoom)
    let (pw, ph) = app.win.window.physical_size();
    let root = app.rect("root");
    assert!((root.width - pw as f32 / 3.0).abs() < 0.01, "{root:?}");
    assert!((root.height - ph as f32 / 3.0).abs() < 0.01, "{root:?}");
    // @media (width) sees the CSS px: 266.7 is less than 400, more than 250
    assert_eq!(app.color("a"), renderfi::Value::Color(0xff00ff00));
    app.win.set_zoom(2.0);
    app.frames(2);
    assert_eq!(app.rect("root").width, 200.0);
    assert_eq!(app.color("a"), renderfi::Value::Color(0xffff0000), "@media (max-width: 250px) at 200 %");
    // back to 100 %, and out of range
    app.win.set_zoom(1.0);
    app.frames(2);
    assert_eq!(app.rect("root").width, 400.0);
    app.win.set_zoom(100.0);
    assert_eq!(app.win.zoom(), zoom::RANGE.1);
    app.win.set_zoom(f32::NAN);
    assert_eq!(app.win.zoom(), 1.0);
}

#[test]
fn a_tap_at_a_device_position_hits_the_node_there() {
    let mut app = App::open(BOXES, "", (400, 300), 1.0);
    // 100 %: window x 150 is in b (100..200)
    app.tap(150.0, 50.0);
    assert_eq!(app.win.ui.seen, ["b"]);
    app.win.ui.seen.clear();
    app.win.set_zoom(1.5);
    app.frames(2);
    // 150 %: b is at window x 150..300, c at 300..450
    let b = app.rect("b");
    assert_eq!((b.x, b.width), (100.0, 100.0), "the layout is in CSS px");
    app.tap(140.0, 50.0);
    app.tap(160.0, 50.0);
    app.tap(310.0, 140.0);
    // (y 140 is 93 CSS px: still in the boxes)
    assert_eq!(app.win.ui.seen, ["a", "b", "c"]);
    assert_eq!(app.win.to_window(b.x, b.y), (150.0, 0.0));
    assert_eq!(app.win.to_css(150.0, 0.0), (100.0, 0.0));
}

#[test]
fn text_is_drawn_at_the_new_scale_not_stretched() {
    const TEXT: &str = r#"<box style="width: 100%; height: 100%; background-color: #ffffff; padding: 4"><text style="font-size: 14; color: #000000">Zoom 150 %, sharp text</text></box>"#;
    // a window of 300 x 80 at scale 1 with the content at 200 %, and one
    // of 150 x 40 at scale 2: both lay out 150 x 40 CSS px and draw 300 x
    // 80 device pixels, so the pixels are the same, glyph by glyph
    let mut zoomed = App::open(TEXT, "", (300, 80), 1.0);
    zoomed.win.set_zoom(2.0);
    zoomed.frames(2);
    let hidpi = App::open(TEXT, "", (150, 40), 2.0);
    let (a, aw, ah) = zoomed.win.window.last_frame().expect("a CPU frame");
    let (b, bw, bh) = hidpi.win.window.last_frame().expect("a CPU frame");
    assert_eq!((aw, ah), (300, 80));
    assert_eq!((aw, ah), (bw, bh));
    let ink = a.iter().filter(|&&p| p & 0xffffff != 0xffffff).count();
    assert!(ink > 200, "the text has ink: {ink} pixels");
    assert!(a == b, "the zoomed frame is the frame of a window at scale 2");
    // at 100 % the same window draws other pixels (smaller text)
    zoomed.win.set_zoom(1.0);
    zoomed.frames(2);
    let (c, ..) = zoomed.win.window.last_frame().unwrap();
    assert!(c != a);
}

#[test]
fn the_input_methods_caret_is_in_window_units() {
    let markup = r#"<box style="padding: 20"><input id="f" style="width: 120"/></box>"#;
    let mut app = App::open(markup, "", (400, 300), 1.0);
    app.win.set_zoom(1.5);
    app.frames(2);
    let f = app.rect("f");
    app.tap((f.x + 10.0) * 1.5, (f.y + f.height / 2.0) * 1.5);
    let ui = &app.win.ui.ui;
    assert_eq!(ui.focused(), ui.find("f"));
    let css = ui.ime_area().expect("a caret");
    let (x, y, w, h) = app.win.window.ime_state().unwrap().cursor_area.expect("the window has the caret");
    assert_eq!((x, y, w, h), (css.x * 1.5, css.y * 1.5, css.width * 1.5, css.height * 1.5));
}

#[test]
fn the_content_at_the_top_of_a_scroll_container_stays_there() {
    // rows of text that wrap: at another zoom (another width in CSS px)
    // they have other heights, and the same scroll offset shows other rows
    let rows: String = (0..60).map(|i| format!(r#"<text id="r{i}" style="flex-shrink: 0">Row {i}: a line of text that wraps when the window gets narrow in CSS px</text>"#)).collect();
    let markup = format!(r#"<box style="width: 100%; height: 100%; flex-direction: column"><box id="bar" style="height: 30; flex-shrink: 0"/><box id="list" style="flex-grow: 1; min-height: 0; overflow: auto; flex-direction: column">{rows}</box></box>"#);
    let mut app = App::open(&markup, "", (400, 300), 1.0);
    let list = app.win.ui.ui.find("list").unwrap();
    // row 20 at the top of the list
    let r20 = app.rect("r20");
    let top = app.rect("list").y;
    app.win.ui.ui.set_scroll_offset(list, 0.0, r20.y - top);
    app.frames(1);
    assert!((app.rect("r20").y - top).abs() < 0.5);
    for zoom in [2.0, 1.25, 0.67] {
        app.win.set_zoom(zoom);
        app.frames(2);
        let (row, list_top) = (app.rect("r20"), app.rect("list").y);
        assert!((row.y - list_top).abs() < 1.0, "at {zoom}: row 20 at {} and the list at {list_top}", row.y);
    }
}

#[test]
fn the_browsers_steps_and_keys() {
    assert_eq!(zoom::step_in(1.0), 1.1);
    assert_eq!(zoom::step_out(1.0), 0.9);
    assert_eq!(zoom::step_in(2.0), 2.0);
    assert_eq!(zoom::step_out(0.5), 0.5);
    // between two steps: the next one
    assert_eq!(zoom::step_in(1.3), 1.5);
    assert_eq!(zoom::step_out(1.3), 1.25);
    let key = |c: char, ctrl: bool| Input::Key { key: renderfi::Key::Char(c), pressed: true, mods: renderfi::Modifiers { ctrl, ..Default::default() } };
    assert_eq!(zoom::shortcut(&key('=', true)), Some(zoom::Shortcut::In));
    assert_eq!(zoom::shortcut(&key('+', true)), Some(zoom::Shortcut::In));
    assert_eq!(zoom::shortcut(&key('-', true)), Some(zoom::Shortcut::Out));
    assert_eq!(zoom::shortcut(&key('0', true)), Some(zoom::Shortcut::Reset));
    assert_eq!(zoom::shortcut(&key('0', false)), None);
    assert_eq!(zoom::shortcut(&key('a', true)), None);
    assert_eq!(zoom::Shortcut::Reset.apply(1.75), 1.0);
}

/// The test driver (`rf_app::testing::AppDriver`) at 150 %: on a desktop
/// and on an iPhone (scale 3, touch), the layout is the window divided by
/// the zoom, and a tap on an element (aimed in CSS px, sent in window
/// units) reaches it.
#[test]
fn the_test_driver_at_150_percent() {
    use rf_app::testing::{AppDriver, Device};
    use rf_testkit::id;
    for device in [Device::desktop(), Device::iphone()] {
        let (width, _) = device.size;
        let mut d = AppDriver::open(device, |_| {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(BOXES).unwrap();
            ui.set_root(root).unwrap();
            Stage { ui, seen: Vec::new() }
        });
        d.run_frames(2);
        d.win.set_zoom(1.5);
        d.run_frames(2);
        let root = d.rect(&id("root"));
        assert!((root.width - width as f32 / 1.5).abs() < 0.01, "{root:?}");
        for target in ["c", "a", "b"] {
            d.tap(id(target));
        }
        assert_eq!(d.app().seen, ["c", "a", "b"]);
    }
}
