//! The app loop of docs/guide/app-loop.md: a window with widgets, the
//! Vulkan or CPU renderer, clipboard, input methods and wake-ups from threads.
//!
//!   cargo run --release -p renderfi --example guide_app             # a window
//!   RF_RENDERER=cpu cargo run --release -p renderfi --example guide_app   # force the CPU renderer
//!
//! `main` runs the same `App` on the headless backend and writes out/guide/app.png.

#[path = "../tests/common/guide.rs"]
mod common;

use common::base_ui;
use renderfi::{Action, Input, Row, Ui, Value, atoms};
use rf_app::{Renderer, cursor_icon, map_button, map_key, map_mods};
use rf_platform as pf;
use rf_widgets::Widgets;
use std::time::Duration;

pub fn main() {
    headless_demo();
    if std::env::args().any(|a| a == "window") {
        run().expect("window");
    }
}

// region: app-markup
const NOTES: &str = r##"
<box class="app">
  <style> .note { height: 26; padding: 0 8; border-radius: 4; background-color: var(--panel); align-items: center } </style>
  <text class="title">Notes</text>
  <input id="note" class="field" placeholder="Type a note and press Enter" on-submit="note.add"/>
  <repeat each={notes} style="flex-direction: column; gap: 4"><box class="note"><text text={item.text}/></box></repeat>
  <checkbox id="shout" on-change="shout">Shout</checkbox>
  <text class="muted" text={status}/>
</box>"##;
// endregion

// region: app
pub struct App {
    pub ui: Ui,
    pub widgets: Widgets,
    notes: Vec<String>,
    shout: bool,
    /// Show a frame even if nothing changed (the window was exposed).
    force: bool,
    last_cursor: pf::CursorIcon,
}

impl App {
    pub fn new() -> App {
        let mut ui = base_ui(); // widget types, the default widget look, a theme
        let root = ui.load_markup(NOTES).expect("markup");
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).unwrap(); // after the markup: it builds the widgets' parts
        let mut app = App { ui, widgets, notes: Vec::new(), shout: false, force: true, last_cursor: pf::CursorIcon::Default };
        app.show_notes();
        app
    }

    fn show_notes(&mut self) {
        let rows = self.notes.iter().enumerate().map(|(i, n)| Row::new(i.to_string()).with("text", n.as_str())).collect();
        self.ui.set_list("notes", rows);
        self.ui.set_data("status", format!("{} note(s)", self.notes.len()));
    }

    /// App logic: what the named actions do. Returns false to quit.
    fn action(&mut self, a: &Action) -> bool {
        match &*a.name {
            "note.add" => {
                let text = match self.ui.get(a.node, atoms::TEXT) {
                    Ok(Value::String(s)) => s.to_string(),
                    _ => String::new(),
                };
                if !text.is_empty() {
                    self.notes.push(if self.shout { text.to_uppercase() } else { text });
                    self.ui.set(a.node, atoms::TEXT, "").unwrap(); // clear the field; the caret follows
                    self.show_notes();
                }
            }
            "shout" => self.shout = rf_widgets::check::checked(&self.ui, a.node),
            _ => {}
        }
        true
    }

    /// One window event. Returns false when the app should quit.
    pub fn event(&mut self, window: &mut pf::Window, event: pf::Event) -> bool {
        let ui = &mut self.ui;
        let actions = match event {
            pf::Event::CloseRequested { .. } => return false,
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.force = true;
                Vec::new()
            }
            // Widgets::input is Ui::input plus the widgets' own behavior (popups, drags, shortcuts).
            pf::Event::PointerMoved { x, y, .. } => self.widgets.input(ui, Input::PointerMove { x, y }),
            pf::Event::PointerLeft { .. } => self.widgets.input(ui, Input::PointerLeave),
            pf::Event::PointerButton { x, y, button, pressed, mods, .. } => {
                let button = map_button(button);
                let event = if pressed { Input::PointerDown { x, y, button, mods: map_mods(mods) } } else { Input::PointerUp { x, y, button } };
                self.widgets.input(ui, event)
            }
            pf::Event::Wheel { dx, dy, .. } => self.widgets.input(ui, Input::Wheel { dx, dy }),
            pf::Event::Key { key, pressed, mods, .. } => {
                // A lone Shift or Ctrl has no Key: tell the UI the modifiers anyway (drags read them).
                let mut m = map_mods(mods);
                match key {
                    pf::Key::Shift => m.shift = pressed,
                    pf::Key::Control => m.ctrl = pressed,
                    pf::Key::Alt => m.alt = pressed,
                    _ => {}
                }
                ui.set_modifiers(m);
                // The app owns the clipboard: copy and cut here, paste arrives later as Event::Clipboard.
                if pressed && mods.ctrl && ui.editing().is_some() {
                    match key {
                        pf::Key::Char('c') | pf::Key::Char('x') => {
                            if let Some(text) = ui.selected_text() {
                                window.set_clipboard(&text);
                                if key == pf::Key::Char('x') {
                                    ui.insert_text("");
                                }
                            }
                        }
                        pf::Key::Char('v') => window.request_clipboard(),
                        _ => {}
                    }
                }
                // App shortcuts only while no text is typed and no popup is open.
                if pressed && mods.ctrl && key == pf::Key::Char('q') && ui.editing().is_none() && !self.widgets.popup_open() {
                    return false;
                }
                match map_key(&key) {
                    Some(k) => self.widgets.input(ui, Input::Key { key: k, pressed, mods: map_mods(mods) }),
                    None => Vec::new(),
                }
            }
            // Typed text and input-method results. Only a text field takes them.
            pf::Event::Text { text, .. } if ui.editing().is_some() => self.widgets.input(ui, Input::Text(text)),
            pf::Event::ImePreedit { text, .. } => self.widgets.input(ui, Input::ImePreedit(text)),
            pf::Event::Clipboard { text: Some(text), .. } => ui.insert_text(&text),
            _ => Vec::new(),
        };
        actions.iter().all(|a| self.action(a))
    }

    /// Actions that come from elsewhere (a screen reader): the widgets take theirs first.
    pub fn asked(&mut self, actions: Vec<Action>) -> bool {
        let rest = self.widgets.handle_all(&mut self.ui, actions);
        rest.iter().all(|a| self.action(a))
    }

    /// How long the loop may sleep: until the next event, or until something needs a frame.
    pub fn timeout(&self) -> Option<Duration> {
        if self.ui.is_animating() {
            return Some(Duration::from_millis(8)); // a transition is running
        }
        // a tooltip is waiting to show
        self.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)))
    }

    /// Update, and draw only if the picture would change. Idle apps do no work.
    /// Returns true when it drew.
    pub fn draw(&mut self, window: &mut pf::Window, renderer: &mut Renderer) -> bool {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = self.ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // After the update: build the parts of new widgets, place popups and tooltips.
        let widgets_changed = self.widgets.frame(&mut self.ui);
        if !(changed || widgets_changed || self.force) {
            return false;
        }
        self.force = false;
        if let Err(e) = renderer.draw(&mut self.ui, window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        // The input method is on only while a text field is edited, and its list sits at the caret.
        window.set_ime_allowed(self.ui.editing().is_some());
        if let Some(r) = self.ui.ime_area() {
            window.set_ime_cursor_area(r.x, r.y, r.width, r.height);
        }
        let cursor = cursor_icon(&self.ui);
        if cursor != self.last_cursor {
            window.set_cursor(cursor);
            self.last_cursor = cursor;
        }
        for warning in self.ui.take_warnings() {
            eprintln!("warning: {warning}");
        }
        true
    }
}

impl Default for App {
    fn default() -> Self {
        App::new()
    }
}

pub fn run() -> Result<(), pf::Error> {
    let mut platform = pf::Platform::new()?;
    let desc = pf::WindowDesc { title: "Notes".into(), width: 420, height: 320, app_id: "renderfi.notes".into(), ..Default::default() };
    let mut window = platform.create_window(&desc)?;
    // Declared after the window, so it is dropped (and its GPU surface freed) first.
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
    // Threads call `waker.wake()` after they send data, so the loop wakes up.
    let _waker = platform.waker();
    // Screen readers (Orca on Linux): off, and free, until one runs.
    let mut access = rf_app::accessibility(&platform, "Notes");
    let mut app = App::new();
    loop {
        for event in platform.wait_events(app.timeout()) {
            if let pf::Event::Focused { focused, .. } = event {
                access.set_window("Notes", focused);
            }
            if !app.event(&mut window, event) {
                return Ok(());
            }
        }
        // What a screen reader asked for (press a button, set a field's text), handled like input.
        let asked = access.actions(&mut app.ui);
        if !app.asked(asked) {
            return Ok(());
        }
        let drew = app.draw(&mut window, &mut renderer);
        access.update(&app.ui, drew);
    }
}
// endregion

/// The same `App`, on the headless backend: typing, a paste and a click.
pub fn headless_demo() {
    let mut platform = pf::Platform::headless();
    let mut window = platform.create_window(&pf::WindowDesc { width: 420, height: 320, ..Default::default() }).unwrap();
    let mut renderer = Renderer::new(&window);
    assert_eq!(renderer.name(), "CPU (fatmap)");
    let mut app = App::new();
    app.ui.set_time(0.0);
    let id = window.id();
    let step = |platform: &mut pf::Platform, window: &mut pf::Window, app: &mut App, renderer: &mut Renderer, events: Vec<pf::Event>| {
        for e in events {
            platform.inject(e);
        }
        for e in platform.wait_events(Some(Duration::from_millis(1))) {
            assert!(app.event(window, e));
        }
        app.draw(window, renderer);
    };
    let mods = pf::Modifiers::default();
    step(&mut platform, &mut window, &mut app, &mut renderer, vec![pf::Event::Resized { window: id, width: 420, height: 320, scale: 1.0 }]);
    // click the input, type, paste (the answer of request_clipboard), press Enter
    let input = app.ui.find("note").unwrap();
    let r = app.ui.layout(input).unwrap().rect;
    let (x, y) = (r.x + 10.0, r.y + r.height / 2.0);
    let click = |down| pf::Event::PointerButton { window: id, x, y, button: pf::MouseButton::Left, pressed: down, mods };
    step(&mut platform, &mut window, &mut app, &mut renderer, vec![pf::Event::PointerMoved { window: id, x, y }, click(true), click(false)]);
    assert!(app.ui.editing().is_some());
    let text = |t: &str| pf::Event::Text { window: id, text: t.into() };
    let enter = |down| pf::Event::Key { window: id, key: pf::Key::Enter, pressed: down, repeat: false, mods };
    step(&mut platform, &mut window, &mut app, &mut renderer, vec![text("Buy milk"), enter(true), enter(false)]);
    step(&mut platform, &mut window, &mut app, &mut renderer, vec![pf::Event::Clipboard { window: id, text: Some("Call Ada".into()) }, enter(true), enter(false)]);
    assert_eq!(app.notes, ["Buy milk", "Call Ada"]);
    assert_eq!(window.ime_state().map(|s| s.allowed), Some(true));
    app.ui.set_time(1.0);
    step(&mut platform, &mut window, &mut app, &mut renderer, vec![]);
    app.ui.render_to_png(&common::out_dir().join("app.png"), 420, 320, 1.0).unwrap();
    assert!(!app.event(&mut window, pf::Event::CloseRequested { window: id }));
}
