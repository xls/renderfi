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
    drop_files();
    clipboard_formats();
    // two windows on the headless backend: the first event closes the main one
    let mut platform = pf::Platform::headless();
    platform.inject(pf::Event::CloseRequested { window: pf::WindowId(1) });
    two_windows(&mut platform).unwrap();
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
    /// The developer tools: the profiler (Ctrl+Shift+P) and, in debug mode,
    /// the inspector (Ctrl+Shift+C) and the protocol for `rf-inspect`.
    pub tools: rf_app::ToolHost,
    /// Frames in step with the display: one per display frame while
    /// something animates, none while nothing does.
    pub clock: rf_app::FrameClock,
}

impl App {
    pub fn new() -> App {
        let mut ui = base_ui(); // widget types, the default widget look, a theme
        let root = ui.load_markup(NOTES).expect("markup");
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).unwrap(); // after the markup: it builds the widgets' parts
        let tools = rf_app::ToolHost::new(&mut ui).unwrap();
        let mut app = App { ui, widgets, notes: Vec::new(), shout: false, force: true, last_cursor: pf::CursorIcon::Default, tools, clock: rf_app::FrameClock::new() };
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
        // The display's frame events are the clock's.
        if self.clock.event(window.id(), &event) {
            return true;
        }
        // Then the tools: their shortcuts, their own windows, input over them.
        if self.tools.event(&mut self.ui, &event) {
            return true;
        }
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
            // wheel notches glide, touchpads follow and fling
            e @ (pf::Event::Wheel { .. } | pf::Event::ScrollPhase { .. }) => rf_app::map_event(&e).map(|i| self.widgets.input(ui, i)).unwrap_or_default(),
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
                if pressed && mods.command() && ui.editing().is_some() {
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
                if pressed && mods.command() && key == pf::Key::Char('q') && ui.editing().is_none() && !self.widgets.popup_open() {
                    return false;
                }
                // F2: the layout editor on or off (Ctrl+Shift+E does the same in every app with the tools).
                if pressed && key == pf::Key::F(2) {
                    self.tools.set_editing(ui, !self.tools.is_editing());
                    return true;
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

    /// How long the loop may sleep: until the next event, or until a timer is due.
    /// A running transition needs no timer: the display's frame events wake the loop.
    pub fn timeout(&self) -> Option<Duration> {
        // a tooltip is waiting to show, or a tool wants a turn
        let tooltip = self.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)));
        [self.clock.timeout(), tooltip, self.tools.timeout(&self.ui)].into_iter().flatten().min()
    }

    /// Update, and draw only if the picture would change. Idle apps do no work.
    /// Returns true when it drew.
    pub fn draw(&mut self, platform: &mut pf::Platform, window: &mut pf::Window, renderer: &mut Renderer) -> bool {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        // The tools' turn: they answer `rf-inspect`, and draw their own windows.
        self.force |= self.tools.frame(platform, renderer, &mut self.ui);
        // May the window draw now? Not while the last frame is on its way to the
        // screen: then the display's next frame event wakes the loop, and the
        // frame made then has all the input that came meanwhile.
        if !self.clock.begin(window, renderer, &mut self.ui) {
            return false;
        }
        // (the UI clock now shows the time the frame will be on the screen)
        let changed = self.ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // After the update: build the parts of new widgets, place popups and tooltips.
        let widgets_changed = self.widgets.frame(&mut self.ui);
        if !(changed || widgets_changed || self.force) {
            self.clock.end(window, renderer, &self.ui, false);
            return false;
        }
        self.force = false;
        // (the app's frame, with the tools that are open over it on top)
        if let Err(e) = self.tools.draw(renderer, &mut self.ui, window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        // The frame is out. While something animates, the next one is asked of the display.
        self.clock.end(window, renderer, &self.ui, true);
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
        // (input that `rf-inspect click ...` sent comes with the events)
        let events = platform.wait_events(app.timeout());
        for event in app.tools.events(&window, events) {
            if let pf::Event::Focused { focused, .. } = event {
                access.set_window("Notes", focused);
            }
            if !app.event(&mut window, event) {
                return Ok(());
            }
        }
        // What a screen reader asked for (press a button, set a field's text), handled like input.
        let mut asked = access.actions(&mut app.ui);
        asked.retain(|a| !rf_app::clipboard_action(&mut window, &mut app.ui, a)); // copy, cut, paste: the app owns the clipboard
        if !app.asked(asked) {
            return Ok(());
        }
        let drew = app.draw(&mut platform, &mut window, &mut renderer);
        rf_app::update_access(&mut access, &window, &app.ui, drew);
    }
}
// endregion

// region: drops
const DROP_ZONE: &str = r##"
<box class="app">
  <style>
    .zone { height: 80; border-radius: 6; background-color: var(--panel); align-items: center; justify-content: center }
    .zone:drop-target { background-color: var(--accent) }
  </style>
  <box id="zone" class="zone" on-drop="open.files" drop-accept="files"><text>Drop files here</text></box>
</box>"##;

/// Files dragged from a file manager onto the zone. The window reports the
/// drag; the UI finds the node that takes it (`on-drop`, `drop-accept`);
/// `answer_drag` tells the window to accept the file list there, or refuse.
pub fn drop_files() -> Vec<String> {
    let mut platform = pf::Platform::headless();
    let mut window = platform.create_window(&pf::WindowDesc { width: 300, height: 120, ..Default::default() }).unwrap();
    let mut ui = base_ui();
    let root = ui.load_markup(DROP_ZONE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 120.0);
    let mut opened = Vec::new();
    let mut handle = |ui: &mut Ui, window: &mut pf::Window, event: pf::Event| {
        // DragEnter, DragMove, DragLeave and Drop become UI input like the pointer
        let actions = rf_app::map_event(&event).map(|i| ui.input(i)).unwrap_or_default();
        rf_app::answer_drag(ui, window, &event); // accept the format the node under the pointer takes
        for a in actions {
            if &*a.name == "open.files" && a.event == "drop" {
                // the payload: the paths, one per line (text drops give the text)
                opened.extend(a.payload.as_str().unwrap_or_default().lines().map(String::from));
            }
        }
    };
    // what a file manager sends: a drag with a file list enters, moves, and drops
    let id = window.id();
    platform.inject(pf::Event::DragEnter { window: id, x: 150.0, y: 40.0, mimes: vec!["text/uri-list".into(), "text/plain".into()] });
    platform.inject(pf::Event::DragMove { window: id, x: 160.0, y: 45.0 });
    for e in platform.wait_events(Some(Duration::ZERO)) {
        handle(&mut ui, &mut window, e);
    }
    let zone = ui.find("zone").unwrap();
    assert_eq!(ui.drop_target(), Some(zone)); // it matches :drop-target now
    platform.inject_drop(id, 160.0, 45.0, &pf::MimeData::new().with_paths(&["/home/me/notes.txt", "/home/me/my photo.png"]));
    for e in platform.wait_events(Some(Duration::ZERO)) {
        handle(&mut ui, &mut window, e);
    }
    assert_eq!(opened, ["/home/me/notes.txt", "/home/me/my photo.png"]);
    opened
}
// endregion

// region: clipboard-data
/// Copy in several formats, paste the best one, and the primary selection
/// (Linux: the selected text, pasted with the middle button).
pub fn clipboard_formats() {
    let mut platform = pf::Platform::headless(); // its clipboard is not the desktop's
    let mut window = platform.create_window(&pf::WindowDesc::default()).unwrap();
    let png = rf_app::encode_png(&[0xff4a_8cff; 4], 2, 2).unwrap(); // a 2x2 blue image
    let data = pf::MimeData::from_text("blue").with_html("<b>blue</b>").with_png(png);
    window.set_clipboard_data(pf::Selection::Clipboard, data);
    window.set_clipboard_data(pf::Selection::Primary, pf::MimeData::from_text("selected words"));
    // the first format in the list that the clipboard offers
    window.request_clipboard_data(pf::Selection::Clipboard, &[pf::mime::PNG, pf::mime::TEXT]);
    window.request_clipboard_data(pf::Selection::Primary, &[pf::mime::TEXT]);
    let mut got = Vec::new();
    for event in platform.wait_events(Some(Duration::ZERO)) {
        let pf::Event::ClipboardData { selection, data: Some(item), .. } = event else { continue };
        if item.mime == pf::mime::PNG {
            let image = renderfi::rf_image::decode(&item.bytes).unwrap();
            got.push(format!("{selection:?}: a {}x{} image", image.width(), image.height()));
        } else {
            got.push(format!("{selection:?}: {}", item.text().unwrap_or_default()));
        }
    }
    assert_eq!(got, ["Clipboard: a 2x2 image", "Primary: selected words"]);
}
// endregion

// region: windows
/// Two windows, each with its own `Ui`. `rf_app::AppWindow` holds a window,
/// its UI and its renderer; the second renderer shares the first one's GPU
/// device. Every event names its window: give it to each, the others
/// ignore it.
pub fn two_windows(platform: &mut pf::Platform) -> Result<(), pf::Error> {
    let ui = |markup: &str| {
        let mut ui = base_ui();
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        ui
    };
    let desc = pf::WindowDesc { title: "Main".into(), width: 600, height: 400, ..Default::default() };
    let mut main = rf_app::AppWindow::open(platform, &desc, ui(r#"<box class="app"><text>Main</text></box>"#), None)?;
    let desc = pf::WindowDesc { title: "Tools".into(), width: 200, height: 300, ..Default::default() };
    let tools_ui = ui(r#"<box class="app"><button on-click="tool.pick">Brush</button></box>"#);
    let mut tools = Some(rf_app::AppWindow::open(platform, &desc, tools_ui, Some(&main.renderer))?);
    loop {
        let timeout = [Some(&main), tools.as_ref()].into_iter().flatten().filter_map(|w| w.timeout()).min();
        for event in platform.wait_events(timeout) {
            if let pf::Event::CloseRequested { window } = event {
                if window == main.id() {
                    return Ok(()); // the tools window closes with the app
                }
                tools = None; // closing the tools window keeps the app
                continue;
            }
            let mut actions = main.event(&event);
            if let Some(t) = &mut tools {
                actions.extend(t.event(&event));
            }
            for a in actions {
                println!("{} from window {:?}", a.name, event.window()); // the app moves data between the UIs here
            }
        }
        main.draw(); // only windows whose picture changed draw
        if let Some(t) = &mut tools {
            t.draw();
        }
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
        app.draw(platform, window, renderer);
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
