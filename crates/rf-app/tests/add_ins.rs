//! Add-ins on the headless backend, in an app loop with only a frame
//! clock and a renderer: the one line `rf_app::tools::install` gives the
//! profiler and the inspector on their keys, input over a tool does not
//! reach the app, the tools draw over the app and in windows of their own,
//! the environment can put the tools in with no line at all, and the
//! hooks of an add-in of one's own are called in order.

#![cfg(feature = "tools")]

use renderfi::{Input, Key, Modifiers, Ui};
use rf_app::rf_tool::Mode;
use rf_app::tools::{with_inspector, with_profiler};
use rf_app::{AddIn, Claims, FrameClock, FrameContext, Renderer};
use rf_platform as pf;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const W: u32 = 800;
const H: u32 = 600;

const MARKUP: &str = r##"<box id="app" style="width: 100%; height: 100%; background-color: #204060" on-click="app.click"><text>app</text></box>"##;

/// An app with the smallest loop: a frame clock, `map_event` and
/// `Ui::input`, and `Renderer::draw`. No line for the tools.
struct App {
    platform: pf::Platform,
    renderer: Renderer,
    window: pf::Window,
    ui: Ui,
    clock: FrameClock,
    /// The actions the app's own input handling got.
    actions: Vec<String>,
    /// Events of other windows that reached the app.
    strays: usize,
    drawn: u32,
}

impl App {
    fn new(install: bool) -> App {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc { width: W, height: H, ..Default::default() }).unwrap();
        let renderer = Renderer::new(&window);
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        if install {
            rf_app::tools::install(&mut ui);
        }
        App { platform, renderer, window, ui, clock: FrameClock::unpaced(), actions: Vec::new(), strays: 0, drawn: 0 }
    }

    fn turn(&mut self) {
        for event in self.platform.wait_events(Some(Duration::ZERO)) {
            if self.clock.event(self.window.id(), &event) {
                continue;
            }
            if event.window() != self.window.id() {
                self.strays += 1;
                continue;
            }
            if let Some(input) = rf_app::map_event(&event) {
                self.actions.extend(self.ui.input(input).iter().map(|a| a.name.to_string()));
            }
        }
        if self.clock.begin(&mut self.window, &mut self.renderer, &mut self.ui) {
            let drew = self.ui.needs_render(W as f32, H as f32);
            if drew {
                self.renderer.draw(&mut self.ui, &mut self.window, W, H, 1.0).unwrap();
                self.drawn += 1;
            }
            self.clock.end(&mut self.window, &mut self.renderer, &self.ui, drew);
        }
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.turn();
        }
    }

    fn inject(&mut self, event: pf::Event) {
        self.platform.inject(event);
    }

    fn hotkey(&mut self, letter: char) {
        let mods = pf::Modifiers { ctrl: true, shift: true, ..Default::default() };
        self.inject(pf::Event::Key { window: self.window.id(), key: pf::Key::Char(letter.to_ascii_uppercase()), pressed: true, repeat: false, mods });
        self.inject(pf::Event::Key { window: self.window.id(), key: pf::Key::Char(letter.to_ascii_uppercase()), pressed: false, repeat: false, mods });
    }

    fn click(&mut self, x: f32, y: f32) {
        let window = self.window.id();
        let mods = pf::Modifiers::default();
        self.inject(pf::Event::PointerMoved { window, x, y });
        self.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods });
        self.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: false, mods });
    }

    fn pixel(&self, x: u32, y: u32) -> u32 {
        let (pixels, w, _) = self.window.last_frame().expect("a picture");
        pixels[(y * w + x) as usize]
    }

    fn profiler_open(&mut self) -> bool {
        with_profiler(&mut self.ui, |p, _| p.tool.is_open()).expect("the profiler is in")
    }

    fn inspector_open(&mut self) -> bool {
        with_inspector(&mut self.ui, |i, _| i.tool.tool.is_open()).expect("the inspector is in")
    }
}

#[test]
fn one_line_gives_the_profiler_and_the_inspector_on_their_keys() {
    let mut app = App::new(true);
    app.turns(2);
    assert_eq!(rf_app::add_in_names(&mut app.ui), ["inspector", "profiler"]);
    let before = app.pixel(W / 2, H - 40);
    assert!(!app.profiler_open() && !app.inspector_open());

    // Ctrl+Shift+P: the profiler over the lower part of the window
    app.hotkey('p');
    app.turns(3);
    assert!(app.profiler_open(), "Ctrl+Shift+P opens the profiler");
    assert!(app.actions.is_empty(), "the shortcut is not the app's: {:?}", app.actions);
    assert_ne!(app.pixel(W / 2, H - 40), before, "the profiler is drawn over the app");

    // a click over the profiler is the profiler's; one above it is the app's
    app.click(W as f32 / 2.0, H as f32 - 40.0);
    app.turns(2);
    assert!(app.actions.is_empty(), "a click over the profiler reached the app: {:?}", app.actions);
    app.click(W as f32 / 2.0, 20.0);
    app.turns(2);
    assert_eq!(app.actions, ["app.click"], "a click beside the tools is the app's");

    // Ctrl+Shift+I: the inspector over the right side
    app.hotkey('i');
    app.turns(3);
    assert!(app.inspector_open(), "Ctrl+Shift+I opens the inspector");
    app.actions.clear();
    app.click(W as f32 - 40.0, 200.0); // (below its toolbar: the Pick button would start a pick)
    app.turns(2);
    assert!(app.actions.is_empty(), "a click over the inspector reached the app: {:?}", app.actions);

    // and the keys close them again
    app.hotkey('p');
    app.hotkey('i');
    app.turns(3);
    assert!(!app.profiler_open() && !app.inspector_open());
    assert_eq!(app.pixel(W / 2, H - 40), before, "the overlays are gone");
}

#[test]
fn a_tool_claims_its_keys_and_its_picture() {
    let mut app = App::new(true);
    app.turns(1);
    // a key the app would see as its own
    let window = app.window.id();
    let key = |c: char, pressed| pf::Event::Key { window, key: pf::Key::Char(c), pressed, repeat: false, mods: pf::Modifiers::default() };
    app.inject(key('g', true));
    app.turns(1);
    assert!(with_profiler(&mut app.ui, |p, _| !rf_app::rf_tool::Tool::takes_keys(&p.tool)).unwrap());
    // while a tool has the keyboard, the clock takes the keys for it
    with_profiler(&mut app.ui, |p, ui| p.tool.open(ui).unwrap());
    app.turns(1);
    let claims = with_profiler(&mut app.ui, |p, _| p.claims()).unwrap();
    assert_eq!(claims.keys.len(), 1, "the profiler's shortcut");
    assert!(!claims.areas.is_empty(), "the profiler's picture over the app");
}

#[test]
fn a_tool_in_its_own_window_on_the_headless_platform() {
    let mut app = App::new(true);
    with_profiler(&mut app.ui, |p, ui| {
        p.tool.set_mode(ui, Mode::Window).unwrap();
        p.tool.open(ui).unwrap();
    });
    app.turns(3);
    let id = with_profiler(&mut app.ui, |p, _| p.window().map(|w| w.id())).unwrap().expect("the profiler's own window");
    assert_ne!(id, app.window.id());
    assert!(with_profiler(&mut app.ui, |p, _| p.window().unwrap().last_frame().is_some()).unwrap(), "it was drawn");
    // its events are the tool's: closing it closes the profiler, not the app
    app.inject(pf::Event::PointerMoved { window: id, x: 10.0, y: 10.0 });
    app.inject(pf::Event::CloseRequested { window: id });
    app.turns(2);
    assert_eq!(app.strays, 0, "the app saw an event of the tool's window");
    assert!(!app.profiler_open());
    assert!(with_profiler(&mut app.ui, |p, _| p.window().is_none()).unwrap());
}

#[test]
fn the_environment_puts_the_tools_in_with_no_line() {
    // (per thread: other tests are not touched)
    rf_app::tools::set_env_for_tests(Some(true));
    let mut app = App::new(false);
    app.turns(1);
    assert_eq!(rf_app::add_in_names(&mut app.ui), ["inspector", "profiler"], "RF_TOOLS=1 installs the tools");
    app.hotkey('p');
    app.turns(2);
    assert!(app.profiler_open());
    rf_app::tools::set_env_for_tests(Some(false));
    let mut app = App::new(false);
    app.turns(2);
    assert!(rf_app::add_in_names(&mut app.ui).is_empty(), "without it there are none");
    rf_app::tools::set_env_for_tests(None);
}

/// An add-in of one's own that writes down its calls.
struct Probe {
    name: &'static str,
    log: Rc<RefCell<Vec<String>>>,
    /// The key it uses (and claims, when `claim`).
    key: char,
    claim: bool,
    wake: Option<Duration>,
}

impl Probe {
    fn note(&self, what: &str) {
        self.log.borrow_mut().push(format!("{}.{what}", self.name));
    }
}

impl AddIn for Probe {
    fn name(&self) -> &str {
        self.name
    }
    fn event(&mut self, _ui: &mut Ui, input: &Input) -> bool {
        let Input::Key { key: Key::Char(c), pressed: true, .. } = input else { return false };
        self.note(&format!("event {c}"));
        *c == self.key
    }
    fn claims(&self) -> Claims {
        Claims { keys: if self.claim { vec![(Key::Char(self.key), Modifiers::default())] } else { Vec::new() }, ..Claims::default() }
    }
    fn frame(&mut self, cx: &mut FrameContext) -> bool {
        assert!(cx.platform().is_some(), "an add-in can reach the window system");
        self.note("frame");
        false
    }
    fn timeout(&self, _ui: &Ui) -> Option<Duration> {
        self.wake
    }
}

#[test]
fn the_hooks_of_add_ins_are_called_in_order() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(false);
    rf_app::tools::set_env_for_tests(Some(false));
    rf_app::add_in(&mut app.ui, Probe { name: "a", log: log.clone(), key: 'a', claim: false, wake: None });
    rf_app::add_in(&mut app.ui, Probe { name: "b", log: log.clone(), key: 'b', claim: true, wake: Some(Duration::from_secs(7)) });
    app.turns(1);
    assert_eq!(*log.borrow(), ["a.frame", "b.frame"]);
    let wait = app.clock.timeout().expect("an add-in wants a turn");
    assert!(wait <= Duration::from_secs(7) && wait > Duration::from_secs(6), "{wait:?}");
    log.borrow_mut().clear();

    let window = app.window.id();
    let key = |c: char| pf::Event::Key { window, key: pf::Key::Char(c), pressed: true, repeat: false, mods: pf::Modifiers::default() };
    // 'a' goes through the app's UI: a sees it first and keeps it
    app.inject(key('a'));
    // 'b' is claimed: the clock takes it, and at their turn it goes to b first (its shortcut)
    app.inject(key('b'));
    // 'c' is no add-in's: both see it, then the app's UI
    app.inject(key('c'));
    app.turns(1);
    assert_eq!(*log.borrow(), ["a.event a", "a.event c", "b.event c", "b.event b", "a.frame", "b.frame"]);
    rf_app::tools::set_env_for_tests(None);
    assert!(rf_app::remove_add_in::<Probe>(&mut app.ui));
    assert!(rf_app::add_in_names(&mut app.ui).is_empty());
}
