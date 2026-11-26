# The app loop

renderfi has no event loop of its own and no OS code in its core crates. An app is a loop that you write:

1. wait for window events (`rf-platform`),
2. turn them into `Input` and call `ui.input(...)` (or `widgets.input(...)`),
3. handle the **actions** that come back,
4. `ui.needs_render(w, h)`: update the tree, and ask whether the picture changed,
5. if it did, draw it with a renderer (Vulkan or CPU) and present it.

When nothing changes, step 5 is skipped and the loop sleeps. An idle app uses no CPU.

The smallest version is in the [README quick start](README.md#quick-start). This page explains each part, with a complete app: a window with widgets, the GPU renderer with a CPU fallback, the clipboard and input methods.

```rust
// from: crates/renderfi/examples/guide_app.rs#app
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
                    // Clear the field. start_edit puts the caret back to the start of the new text.
                    self.ui.set(a.node, atoms::TEXT, "").unwrap();
                    self.ui.start_edit(a.node);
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
                let button = match button {
                    pf::MouseButton::Left => PointerButton::Primary,
                    pf::MouseButton::Right => PointerButton::Secondary,
                    pf::MouseButton::Middle => PointerButton::Middle,
                    pf::MouseButton::Other(n) => PointerButton::Other(n),
                };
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

    /// How long the loop may sleep: until the next event, or until something needs a frame.
    pub fn timeout(&self) -> Option<Duration> {
        if self.ui.is_animating() {
            return Some(Duration::from_millis(8)); // a transition is running
        }
        // a tooltip is waiting to show
        self.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)))
    }

    /// Update, and draw only if the picture would change. Idle apps do no work.
    pub fn draw(&mut self, window: &mut pf::Window, renderer: &mut Renderer) {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = self.ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // After the update: build the parts of new widgets, place popups and tooltips.
        let widgets_changed = self.widgets.frame(&mut self.ui);
        if !(changed || widgets_changed || self.force) {
            return;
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
    let mut app = App::new();
    loop {
        for event in platform.wait_events(app.timeout()) {
            if !app.event(&mut window, event) {
                return Ok(());
            }
        }
        app.draw(&mut window, &mut renderer);
    }
}
```

Run it with `cargo run --release -p renderfi --example guide_app -- window`.
The same `App` runs on the headless backend in the tests (`guide_app::headless_demo`), so you can test your own loop the same way.

## The platform window

`rf-platform` opens windows and delivers events. It has no dependencies. Native libraries (libwayland, libX11, libxkbcommon) are loaded at run time, so a binary still starts without them.

| item | what it does |
|---|---|
| `Platform::new()` | connect to the best backend: Wayland, else X11. `RF_PLATFORM=wayland`, `x11` or `headless` forces one |
| `Platform::headless()` | a backend with invisible windows and only injected events (tests): `platform.inject(event)` |
| `platform.create_window(&WindowDesc { title, width, height, resizable, app_id })` | width and height are logical pixels |
| `platform.wait_events(timeout) -> Vec<Event>` | wait for events. `None`: until one comes. `Some(d)`: at most `d` |
| `platform.waker()` | a `Waker` (`Clone + Send`) that makes a blocked `wait_events` return. Call `waker.wake()` from other threads |
| `window.physical_size()`, `window.scale()` | the size to draw in device pixels, and device pixels per logical pixel |
| `window.present(pixels, w, h, stride)` | show a frame of premultiplied `0xAARRGGBB` pixels (the CPU path) |
| `window.set_cursor(CursorIcon)`, `set_title`, `request_redraw` | |
| `window.raw_handle()` | the native handles for GPU surfaces (`Wayland`, `Xlib`, or `Headless`) |

Environment variables: `RF_PLATFORM` (backend), `RF_SCALE` (scale for X11, overrides `Xft.dpi`), `RF_PLATFORM_LOG=1` (log backend activity).
Windows, macOS, iOS and Android come later behind the same API. On a platform you embed in, skip `rf-platform`: give the core input events, and take pixels or a display list out.

**Sizes.** Everything in the UI is in *logical pixels*. A window of `1600 x 1000` logical pixels at scale 2.0 has `3200 x 2000` device pixels. Layout uses the logical size: `needs_render(pw as f32 / scale, ph as f32 / scale)`.

## Input mapping

Window events become `Input` values. The `Ui` hit-tests against the last layout, so **update before the first input** (the loop above does, because `draw` runs after each batch of events).

| `rf_platform::Event` | `renderfi::Input` |
|---|---|
| `PointerMoved { x, y }` | `PointerMove { x, y }` |
| `PointerLeft` | `PointerLeave` |
| `PointerButton { x, y, button, pressed, mods }` | `PointerDown { x, y, button, mods }` or `PointerUp { x, y, button }` |
| `Wheel { dx, dy }` | `Wheel { dx, dy }` (pass as is) |
| `Key { key, pressed, mods }` | `Key { key, pressed, mods }` for the keys the UI knows |
| `Text { text }` | `Text(text)`, only while a field is edited (`ui.editing().is_some()`) |
| `ImePreedit { text }` | `ImePreedit(text)` |
| `Clipboard { text: Some(t) }` | `ui.insert_text(&t)` |
| `Resized`, `RedrawRequested` | no input: draw a frame even if nothing changed |
| `CloseRequested` | quit |

```rust
// from: crates/renderfi/examples/guide_app.rs#input-map
pub fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
}

/// Keys the UI knows. Others (Shift alone, Insert...) are not sent.
pub fn map_key(k: &pf::Key) -> Option<Key> {
    Some(match k {
        pf::Key::Char(c) => Key::Char(*c),
        pf::Key::Space => Key::Char(' '),
        pf::Key::Enter => Key::Enter,
        pf::Key::Tab => Key::Tab,
        pf::Key::Backspace => Key::Backspace,
        pf::Key::Delete => Key::Delete,
        pf::Key::Escape => Key::Escape,
        pf::Key::Left => Key::Left,
        pf::Key::Right => Key::Right,
        pf::Key::Up => Key::Up,
        pf::Key::Down => Key::Down,
        pf::Key::Home => Key::Home,
        pf::Key::End => Key::End,
        pf::Key::PageUp => Key::PageUp,
        pf::Key::PageDown => Key::PageDown,
        pf::Key::F(n) => Key::F(*n),
        _ => return None,
    })
}

/// The `cursor` of the hovered node as a window cursor.
pub fn cursor_icon(ui: &Ui) -> pf::CursorIcon {
    match ui.context().atom_name(ui.cursor()).as_deref().unwrap_or("default") {
        "pointer" => pf::CursorIcon::Pointer,
        "text" => pf::CursorIcon::Text,
        "move" => pf::CursorIcon::Move,
        "ew-resize" => pf::CursorIcon::ResizeHorizontal,
        "ns-resize" => pf::CursorIcon::ResizeVertical,
        "grab" => pf::CursorIcon::Grab,
        "grabbing" => pf::CursorIcon::Grabbing,
        "not-allowed" => pf::CursorIcon::NotAllowed,
        "crosshair" => pf::CursorIcon::Crosshair,
        _ => pf::CursorIcon::Default,
    }
}
```

Notes:

- Coordinates are logical pixels from the top left of the window.
- A lone modifier key (Shift alone) has no `Key`. Call `ui.set_modifiers(mods)` for it, so a running drag sees it in `Action::mods`.
- Typed characters come as `Text`, not as `Key`. Shortcuts come as `Key`. Send `Text` only to a text field, or letters typed for a shortcut would be typed twice.
- Keep app shortcuts out of the way of typing: check `ui.editing().is_none()` and `!widgets.popup_open()` first.
- `ui.cursor()` is the `cursor` property of the hovered node. Map it to the window cursor after drawing.
- Escape closes a popup first, then cancels a drag, then dismisses `on-dismiss` nodes. Only after those should it quit.

## Frames: `needs_render`, `update`, `render`

| call | what it does |
|---|---|
| `ui.update(w, h)` | apply queued changes, cascade, style, lay out. Returns `FrameStats` (`relayout`, timings) |
| `ui.needs_render(w, h)` | `update`, then true if the picture would differ from the last render, or an animation runs |
| `ui.is_animating()` | a transition or animation is running: draw again soon |
| `ui.prepare_frame(w, h)` | `update`, then the display list and fonts for a GPU renderer. Counts as rendered |
| `ui.render_into(&mut surface, scale)` | `update` and draw with the CPU renderer into a `Surface` (`surface size / scale` is the viewport) |
| `ui.render(w, h, scale) -> Surface`, `render_to_png(path, w, h, scale)` | the same into a new surface, headless |
| `ui.set_pixel_scale(scale)` | box edges snap to this pixel grid. `render_into` sets it. GPU apps set it before `prepare_frame` |
| `ui.now()`, `ui.set_time(secs)`, `ui.use_real_time()` | the clock of transitions, animations and tooltips. A fixed clock makes tests and recordings repeatable |

Hover, press and focus changes only restyle. Paint-only changes (colors, opacity, shadows, theme variables) keep the layout. An unchanged frame costs about nothing.

The sleep rule of the loop:

```text
timeout = 8 ms           if ui.is_animating()
        = until tooltip  if widgets.wake_at() is set
        = None (forever) otherwise
```

If you call `ui.set_data` or `ui.set` from an event, no extra call is needed: the next `needs_render` sees it.
If a change comes from another thread, wake the loop with `waker.wake()` (see [Threads](#threads)).

```rust
// from: crates/renderfi/examples/guide_api.rs#api-frame
/// One frame: update, ask, draw. A headless app does the same on every change.
pub fn frames_and_layout() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box id="root" style="padding: 10"><text id="t">Hello</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0); // a fixed clock: transitions and animations are reproducible (for tests)

    let stats = ui.update(320.0, 200.0); // apply queued changes, cascade, style, lay out
    assert!(stats.relayout && stats.nodes == 2);
    let r = ui.layout(ui.find("t").unwrap()).unwrap().rect; // border box in window coordinates
    assert_eq!((r.x, r.y), (10.0, 10.0));
    assert!(ui.needs_render(320.0, 200.0)); // never drawn yet: yes
    let surface = ui.render(320, 200, 1.0); // the CPU renderer: logical size and scale
    assert_eq!((surface.width(), surface.height()), (320, 200));
    assert!(!ui.needs_render(320.0, 200.0)); // nothing changed since the last render
    assert!(!ui.is_animating());

    println!("{}", ui.dump_tree()); // one line per node: type, #id, .classes, [x y w h], properties
    println!("{}", ui.dump_accessibility()); // what a screen reader sees
    ui.set_debug_overlay(true); // outline and label of the hovered node
    ui.set_debug_overlay(false);
    for problem in ui.take_errors() {
        eprintln!("a queued change failed: {problem:?}");
    }
    assert!(ui.take_warnings().is_empty());
}
```

## Renderers

| renderer | use | how |
|---|---|---|
| Vulkan | windows on Linux (and Android later) | `rf_vulkan::VulkanRenderer`. Needs a Vulkan 1.3 driver. The library is loaded at run time |
| CPU (fatmap) | headless PNGs, tests, golden images, machines without a GPU, and the fallback | `ui.render_into` / `ui.render_to_png`. Deterministic on every machine and thread count |

D3D12 (Windows) and Metal (macOS, iOS) will plug into the same shared GPU code. Both renderers consume the same display list and blend in sRGB, so screenshots match.

The app picks one when it starts: try Vulkan, and use the CPU renderer if there is none. `RF_RENDERER=cpu` forces the CPU renderer.

```rust
// from: crates/renderfi/examples/guide_app.rs#renderer
/// The GPU renderer, or the CPU one when there is no Vulkan (or `RF_RENDERER=cpu`).
pub enum Renderer {
    Gpu { gpu: Box<VulkanRenderer>, target: SwapchainTarget },
    Cpu { surface: Surface },
}

impl Renderer {
    pub fn new(window: &pf::Window) -> Renderer {
        let cpu = || Renderer::Cpu { surface: Surface::new(1, 1) };
        if std::env::var("RF_RENDERER").as_deref() == Ok("cpu") || matches!(window.raw_handle(), pf::RawHandle::Headless) {
            return cpu();
        }
        let mut gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
            Ok(gpu) => Box::new(gpu),
            Err(e) => {
                eprintln!("Vulkan is not available ({e}); using the CPU renderer");
                return cpu();
            }
        };
        let target = match window.raw_handle() {
            pf::RawHandle::Wayland { display, surface } => gpu.create_wayland_target(display, surface),
            pf::RawHandle::Xlib { display, window } => gpu.create_xlib_target(display, window as _),
            pf::RawHandle::Headless => unreachable!("handled above"),
        };
        match target {
            Ok(target) => Renderer::Gpu { gpu, target },
            Err(e) => {
                eprintln!("no Vulkan surface ({e}); using the CPU renderer");
                cpu()
            }
        }
    }

    pub fn name(&self) -> String {
        match self {
            Renderer::Gpu { gpu, .. } => format!("Vulkan on {}", gpu.device_name()),
            Renderer::Cpu { .. } => "CPU (fatmap)".into(),
        }
    }

    /// Draw one frame of `ui` into the window. `pw`, `ph`: the window's size in device pixels.
    pub fn draw(&mut self, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        match self {
            Renderer::Gpu { gpu, target } => {
                ui.set_pixel_scale(scale);
                let (list, fonts) = ui.prepare_frame(pw as f32 / scale, ph as f32 / scale);
                gpu.present(target, list, fonts, pw, ph, scale, 0xFF00_0000).map_err(|e| e.to_string())
            }
            Renderer::Cpu { surface } => {
                if (surface.width(), surface.height()) != (pw, ph) {
                    *surface = Surface::new(pw.max(1), ph.max(1));
                }
                ui.render_into(surface, scale);
                let (pixels, stride) = surface.pixels();
                window.present(pixels, pw, ph, stride).map_err(|e| e.to_string())
            }
        }
    }
}
```

- The GPU path calls `ui.prepare_frame` and hands the display list to `gpu.present`. The CPU path calls `ui.render_into` and `window.present`.
- Declare the renderer **after** the window, so it is dropped (and its GPU surface freed) first.
- Do not render on every loop turn. Ask `needs_render`.
- `Ui::new()` uses one render worker per core for the CPU renderer. `Ui::with_threads(1)` renders on the calling thread.

## Clipboard

The app owns the clipboard. The UI gives you the selected text and takes inserted text.

- **Copy and cut** (Ctrl+C, Ctrl+X while `ui.editing().is_some()`): `ui.selected_text()` gives the text, `window.set_clipboard(&text)` stores it. For cut, then `ui.insert_text("")`.
- **Paste** (Ctrl+V): `window.request_clipboard()`. The text comes later as `Event::Clipboard { text }` (another app has to send it). Then `ui.insert_text(&text)`. Waiting never blocks the loop. `text` is `None` when the clipboard is empty or holds no text.
- On Wayland, `set_clipboard` works only right after user input (a key press or a click in your window).

The `guide_app` `app` listing above has all three.

## Input methods (IME)

Input methods write Chinese, Japanese, Korean and more. They are off until a text field is edited:

- Each frame: `window.set_ime_allowed(ui.editing().is_some())`.
- `ui.ime_area()` is the caret rectangle. Pass it to `window.set_ime_cursor_area(x, y, w, h)` so the candidate list appears next to it.
- The platform sends `ImePreedit { text }` for text being composed. Pass it as `Input::ImePreedit`: the UI shows it at the caret. An empty text clears it.
- When the user commits, `ImePreedit` with empty text comes first, then `Text`.

## Threads

- **The owner thread** is the thread that made the `Ui`. Keep the `Ui`, the platform and the renderer there. Reads (`get`, `layout`, `find`) are on this thread only.
- **Other threads** change the UI through queues. Changes are applied in order, at the next `ui.update` (a frame boundary).
  - `ui.remote()` gives a `Remote` (`Clone + Send + Sync`). `remote.transaction()` makes a `Transaction`: `create`, `set`, `append_child`, `insert_child`, `detach`, `destroy`, `set_root`. `commit()` queues all of it as one unit, so no frame shows half a panel. A node's handle is valid as soon as `create` returns, even before it exists.
  - `ui.data_sender()` gives a `DataSender` (`Clone + Send`) with `set(path, value)` and `set_list(path, rows)`.
  - A queued change that fails is reported later: `ui.take_errors()`.
- **Wake the loop.** A sleeping `wait_events(None)` does not know a thread queued something. Call `platform.waker().wake()` after you send.
- **In C**: functions marked `any` in the spec can be called from any thread. Use `rfBeginTransaction` and `rfCommitTransaction` (the result is `RF_QUEUED`). A call to an `owner` function from another thread returns `RF_ERROR_WRONG_THREAD`. See [C and bindings](c-and-bindings.md).

```rust
// from: crates/renderfi/examples/guide_data.rs#worker
const JOBS: &str = r##"
<box class="app">
  <box class="card">
    <text text={job.percent}/>
    <box id="log" style="flex-direction: column; gap: 2"/>
  </box>
</box>"##;

/// Work on another thread. Nothing here touches the `Ui` directly:
/// `DataSender` and `Remote` queue their changes, and the next `Ui::update`
/// on the UI thread applies them in order. `wake` makes a sleeping event
/// loop run that update (with rf-platform: `platform.waker()`).
pub fn spawn_worker(ui: &Ui, log: NodeId, wake: impl Fn() + Send + 'static) -> std::thread::JoinHandle<()> {
    let data = ui.data_sender();
    let remote = ui.remote();
    std::thread::spawn(move || {
        for step in 1..=4 {
            std::thread::sleep(std::time::Duration::from_millis(5)); // the real work
            data.set("job.percent", format!("{}% done", step * 25));
            // a transaction applies as one unit: no frame shows half of it
            let mut tx = remote.transaction();
            let line = tx.create("text");
            tx.set(line, "text", format!("step {step} finished"));
            tx.append_child(log, line);
            tx.commit();
            wake();
        }
    })
}
```

Inside a frame the work is parallel: after the changes are applied the tree is read-only, so the core can style, shape text and record paint on workers without locks.
