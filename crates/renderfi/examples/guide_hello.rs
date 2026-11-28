//! The quick start of docs/guide/README.md: a PNG without a window, and a
//! small window app on the CPU renderer.
//!
//!   cargo run --release -p renderfi --example guide_hello          # -> out/guide/hello.png
//!   cargo run --release -p renderfi --example guide_hello -- window # a real window

#[path = "../tests/common/guide.rs"]
mod common;

use renderfi::{Action, Input, Modifiers, PointerButton, Surface, Ui};
use rf_platform as pf;
use std::path::Path;

pub fn main() {
    let png = common::out_dir().join("hello.png");
    std::fs::create_dir_all(common::out_dir()).unwrap();
    hello_png(&png).unwrap();
    headless_demo();
    if std::env::args().any(|a| a == "window") {
        run_window().expect("window");
    }
}

// region: hello
const HELLO: &str = r##"
<box style="flex-direction: column; gap: 10; padding: 20; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .title { font-size: 22; font-weight: bold }
    .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42; cursor: pointer }
    .btn:hover { background-color: #454953 }
  </style>
  <text class="title">Hello renderfi</text>
  <text text={msg}>Click the button.</text>
  <box class="btn" on-click="hello">Say hello</box>
</box>"##;

/// Load markup, lay it out and write a PNG. No window, no GPU.
pub fn hello_png(path: &Path) -> std::io::Result<()> {
    let mut ui = Ui::new();
    let root = ui.load_markup(HELLO).unwrap_or_else(|problems| {
        for p in &problems {
            eprintln!("markup {p}"); // "line:col: message"
        }
        panic!("the markup has errors");
    });
    ui.set_root(root).unwrap();
    ui.render_to_image(path, &renderfi::ImageOptions::new(480, 170))?; // logical size; the format comes from the extension
    println!("{}", ui.dump_tree()); // the layout as text
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}"); // bad CSS values and the like
    }
    Ok(())
}
// endregion

// region: window
/// What the app owns: the `Ui` and its own state. The UI holds no app logic.
pub struct Hello {
    pub ui: Ui,
    clicks: u32,
    surface: Surface,
    /// The window was exposed or resized: show a frame even if nothing changed.
    force: bool,
}

impl Hello {
    pub fn new() -> Hello {
        let mut ui = Ui::new();
        let root = ui.load_markup(HELLO).expect("markup");
        ui.set_root(root).unwrap();
        Hello { ui, clicks: 0, surface: Surface::new(1, 1), force: true }
    }

    /// One window event. Returns false when the app should quit.
    pub fn event(&mut self, event: pf::Event) -> bool {
        let actions = match event {
            pf::Event::CloseRequested { .. } => return false,
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.force = true;
                vec![]
            }
            pf::Event::PointerMoved { x, y, .. } => self.ui.input(Input::PointerMove { x, y }),
            pf::Event::PointerLeft { .. } => self.ui.input(Input::PointerLeave),
            pf::Event::PointerButton { x, y, button: pf::MouseButton::Left, pressed, mods, .. } => {
                let button = PointerButton::Primary;
                let mods = Modifiers { shift: mods.shift, ctrl: mods.ctrl, alt: mods.alt, logo: mods.logo };
                self.ui.input(if pressed { Input::PointerDown { x, y, button, mods } } else { Input::PointerUp { x, y, button } })
            }
            _ => vec![],
        };
        // The UI never calls the app. It returns actions, and the app decides.
        for action in actions {
            self.action(&action);
        }
        true
    }

    fn action(&mut self, action: &Action) {
        if &*action.name == "hello" {
            self.clicks += 1;
            self.ui.set_data("msg", format!("Hello! You clicked {} time(s).", self.clicks));
        }
    }

    /// Draw if the picture changed. `needs_render` also updates the layout.
    pub fn draw(&mut self, window: &mut pf::Window) -> Result<(), pf::Error> {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = self.ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        if !(changed || self.force) {
            return Ok(());
        }
        self.force = false;
        if (self.surface.width(), self.surface.height()) != (pw, ph) {
            self.surface = Surface::new(pw, ph);
        }
        self.ui.render_into(&mut self.surface, scale);
        let (pixels, stride) = self.surface.pixels();
        window.present(pixels, pw, ph, stride)
    }
}

impl Default for Hello {
    fn default() -> Self {
        Hello::new()
    }
}

pub fn run_window() -> Result<(), pf::Error> {
    let mut platform = pf::Platform::new()?;
    let desc = pf::WindowDesc { title: "Hello renderfi".into(), width: 480, height: 170, ..Default::default() };
    let mut window = platform.create_window(&desc)?;
    let mut app = Hello::new();
    // The display's last frame is still on its way: its next frame event wakes us.
    let mut waiting = false;
    loop {
        // Sleep until an event arrives. No timer: while a transition runs,
        // the display's frame events wake the loop, one per display frame.
        for event in platform.wait_events(None) {
            if let pf::Event::Frame { .. } = event {
                waiting = false; // the display takes a new frame
            } else if !app.event(event) {
                return Ok(());
            }
        }
        if waiting {
            continue;
        }
        // Ask to draw. At once when nothing is on its way to the screen;
        // else the answer comes as `Event::Frame`.
        let Some(time) = window.request_frame() else {
            waiting = true;
            continue;
        };
        // Transitions show the state at the time the frame is on the screen.
        app.ui.set_present_time(time.present);
        app.draw(&mut window)?;
        // While something animates, ask for the next frame right away.
        waiting = app.ui.is_animating() && window.request_frame().is_none();
    }
}
// endregion

/// The same `Hello` as the real window, on the headless backend: the
/// events are injected into the platform object, never into the desktop.
pub fn headless_demo() {
    let mut platform = pf::Platform::headless();
    let mut window = platform.create_window(&pf::WindowDesc { width: 480, height: 170, ..Default::default() }).unwrap();
    let mut app = Hello::new();
    let id = window.id();
    platform.inject(pf::Event::Resized { window: id, width: 480, height: 170, scale: 1.0 });
    app.ui.update(480.0, 170.0);
    let button = app.ui.find_by_class("btn")[0];
    let r = app.ui.layout(button).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mods = pf::Modifiers::default();
    platform.inject(pf::Event::PointerMoved { window: id, x, y });
    platform.inject(pf::Event::PointerButton { window: id, x, y, button: pf::MouseButton::Left, pressed: true, mods });
    platform.inject(pf::Event::PointerButton { window: id, x, y, button: pf::MouseButton::Left, pressed: false, mods });
    for event in platform.wait_events(Some(std::time::Duration::from_millis(1))) {
        assert!(app.event(event));
    }
    app.draw(&mut window).unwrap();
    assert_eq!(app.clicks, 1);
    let (pixels, w, h) = window.last_frame().expect("a frame was presented");
    assert_eq!((pixels.len(), w, h), (480 * 170, 480, 170));
    app.ui.render_to_image(&common::out_dir().join("hello-window.png"), &renderfi::ImageOptions::new(480, 170)).unwrap();
    assert!(!app.event(pf::Event::CloseRequested { window: id }));
}
