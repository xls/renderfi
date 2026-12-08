# The app loop

renderfi has no event loop of its own and no OS code in its core crates. An app is a loop that you write:

1. wait for window events (`rf-platform`),
2. turn them into `Input` and call `ui.input(...)` (or `widgets.input(...)`),
3. handle the **actions** that come back,
4. `ui.needs_render(w, h)`: update the tree, and ask whether the picture changed,
5. if it did, draw it with a renderer (the GPU renderer of the system, or the CPU one) and present it.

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
    /// Frames in step with the display: one per display frame while
    /// something animates, none while nothing does.
    pub clock: rf_app::FrameClock,
    /// Copy, cut and paste of the text fields through the window's clipboard.
    pub clipboard: rf_app::ClipboardHost,
}

impl App {
    pub fn new() -> App {
        let mut ui = base_ui(); // widget types, the default widget look, a theme
        let root = ui.load_markup(NOTES).expect("markup");
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).unwrap(); // after the markup: it builds the widgets' parts
        // The developer tools: the profiler (Ctrl+Shift+P), the inspector
        // (Ctrl+Shift+I), the layout editor (Ctrl+Shift+E) and the protocol
        // for `rf-inspect`. They are add-ins of the UI: the loop has no line for them.
        rf_app::tools::install(&mut ui);
        let mut app = App { ui, widgets, notes: Vec::new(), shout: false, force: true, last_cursor: pf::CursorIcon::Default, clock: rf_app::FrameClock::new(), clipboard: rf_app::ClipboardHost::new() };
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
        // The display's frame events are the clock's, and so are the events the
        // tools take (their shortcuts, their own windows, keys for their fields).
        if self.clock.event(window.id(), &event) {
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
                // App shortcuts only while no text is typed and no popup is open.
                if pressed && mods.command() && key == pf::Key::Char('q') && ui.editing().is_none() && !self.widgets.popup_open() {
                    return false;
                }
                // F2: the layout editor on or off (Ctrl+Shift+E does the same in every app with the tools).
                if pressed && key == pf::Key::F(2) {
                    let editing = rf_app::tools::is_editing(ui);
                    rf_app::tools::set_editing(ui, !editing);
                    return true;
                }
                match map_key(&key) {
                    Some(k) => self.widgets.input(ui, Input::Key { key: k, pressed, mods: map_mods(mods) }),
                    None => Vec::new(),
                }
            }
            // Typed text and input-method results. Only a node that takes text gets them.
            pf::Event::Text { text, .. } if ui.takes_text() => self.widgets.input(ui, Input::Text(text)),
            pf::Event::ImePreedit { text, .. } => self.widgets.input(ui, Input::ImePreedit(text)),
            pf::Event::ImeFinish { .. } => self.widgets.input(ui, Input::ImeFinish),
            // Pasted text: the answer to what the ClipboardHost asked for.
            e @ (pf::Event::Clipboard { .. } | pf::Event::ClipboardData { .. }) => self.clipboard.answer(ui, &e).unwrap_or_default(),
            _ => Vec::new(),
        };
        // Copy, cut and paste (Ctrl+C, Cmd+C, Shift+Insert...) are requests of the UI: the window carries them out.
        self.clipboard.serve(window, &mut self.ui);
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
        // a tooltip is waiting to show (the clock also waits for the tools)
        let tooltip = self.widgets.wake_at().map(|t| Duration::from_secs_f64((t - self.ui.now()).max(0.0)));
        [self.clock.timeout(), tooltip].into_iter().flatten().min()
    }

    /// Update, and draw only if the picture would change. Idle apps do no work.
    /// Returns true when it drew.
    pub fn draw(&mut self, window: &mut pf::Window, renderer: &mut Renderer) -> bool {
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        // May the window draw now? Not while the last frame is on its way to the
        // screen: then the display's next frame event wakes the loop, and the
        // frame made then has all the input that came meanwhile. (The tools get
        // their turn here: they answer `rf-inspect` and draw their own windows.)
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
        if let Err(e) = renderer.draw(&mut self.ui, window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        // The frame is out. While something animates, the next one is asked of the display.
        self.clock.end(window, renderer, &self.ui, true);
        // The input method is on only while the focus takes text (a field, a contenteditable node), and its list sits at the caret.
        // A composition the UI kept itself (its field lost the focus): the input method drops its own.
        if self.ui.take_ime_reset() {
            window.reset_ime();
        }
        window.set_ime_allowed(self.ui.takes_text());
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
        for event in platform.wait_events(app.timeout()) {
            if let pf::Event::Focused { focused, .. } = event {
                access.set_window("Notes", focused);
            }
            if !app.event(&mut window, event) {
                return Ok(());
            }
        }
        // What a screen reader asked for (press a button, set a field's text), handled like input.
        // (its copy, cut and paste become requests of the UI, as the keys do, which the window serves)
        let asked = access.actions(&mut app.ui);
        app.clipboard.serve(&mut window, &mut app.ui);
        if !app.asked(asked) {
            return Ok(());
        }
        let drew = app.draw(&mut window, &mut renderer);
        rf_app::update_access(&mut access, &window, &app.ui, drew);
    }
}
```

Run it with `cargo run --release -p renderfi --example guide_app -- window`.
The same `App` runs on the headless backend in the tests (`guide_app::headless_demo`), so you can test your own loop the same way.

### The developer tools need no line in the loop

`rf_app::tools::install(&mut ui)` in `App::new` is the only line for the profiler (Ctrl+Shift+P), the inspector (Ctrl+Shift+I), the layout editor (Ctrl+Shift+E) and the inspection protocol. They are **add-ins** of the UI (`rf_app::AddIn`), and the building blocks of the loop call them by themselves:

| building block | what it does for the add-ins |
|---|---|
| `FrameClock::event` | takes their events: their shortcuts, the events of their own windows, keys while a tool's field has the keyboard, the pointer over a tool |
| `Ui::input` | gives them every other input first: input over a tool never reaches the app |
| `FrameClock::begin` | gives them their turn: protocol answers, their own windows |
| `FrameClock::timeout` | wakes the loop for them |
| `Renderer::draw` | draws them over the app |

A loop without a frame clock still gets them: `Renderer::draw` gives them their turn before it draws. `AppWindow` and `run` use the same parts. With `RF_TOOLS=1` (or `RF_MODE=debug`) the tools come in even without the line. See [Inspecting a running app](inspecting.md#turn-it-on-in-your-app).

### The short way: `AppWindow`

The listing above shows every part. Most apps need less: `rf_app::AppWindow` is a window with its `Ui`, renderer, frame clock and clipboard, and its `event` and `draw` do the work of `App::event` and `App::draw`. A loop with it:

```text
let mut win = rf_app::AppWindow::open(&mut platform, &desc, ui, None)?;
loop {
    for event in platform.wait_events(win.timeout()) {
        if let pf::Event::CloseRequested { .. } = event { return Ok(()); }
        for action in win.event(&event) { /* the app's actions */ }
    }
    win.draw();
}
```

Widgets and other code around the UI go into a `WindowUi` (see `apps/skins` and `apps/showcase`). Every action that `win.event` makes comes from `WindowUi::input`: typed keys and pointer events, a paste answered by the clipboard (`Input::Paste`), a key typed in the system's own field of autofill on iOS (`Input::Autofill`), the end of a drag that left the window (`Input::PointerCancel`). `win.event` returns what `WindowUi::input` returned, and nothing else. So an app can take its actions in `input` and drop what `event` returns, or take them from `event`; either way it misses none. A screen reader's requests come the same way, through `win.access_actions` (`Input::Access`). Write the loop by hand only when the app does something between the steps, as the modeler does with its 3D views.

Work of the app between the events and `win.draw()` is fine: answers of worker threads (a `Waker` ended the wait), timers of the app. A change made there starts transitions and animations as input does. Call `win.draw()` in every turn, also in a turn with no event: the frame clock decides in it whether a frame is due, and asks the display for the next one while something moves. Then the loop needs no timer of its own for motion: `win.timeout()` and the display's frame events wake it (`crates/rf-app/tests/custom_loop.rs` checks a loop of this shape: an animation that a data change starts plays at the display's rate with no input, and an idle window sleeps).

## The platform window

`rf-platform` opens windows and delivers events. It has no dependencies outside this repository. Native libraries (libwayland, libX11, libxkbcommon) are loaded at run time, so a binary still starts without them.

| item | what it does |
|---|---|
| `Platform::new()` | connect to the backend of the system: on Linux Wayland, else X11; on Windows Win32; on macOS AppKit; in a browser the page's canvas. `RF_PLATFORM=wayland`, `x11`, `windows`, `macos`, `web` or `headless` forces one |
| `Platform::headless()` | a backend with invisible windows and only injected events (tests): `platform.inject(event)` |
| `platform.create_window(&WindowDesc { title, width, height, resizable, app_id })` | width and height are logical pixels |
| `platform.wait_events(timeout) -> Vec<Event>` | wait for events. `None`: until one comes. `Some(d)`: at most `d` |
| `platform.waker()` | a `Waker` (`Clone + Send`) that makes a blocked `wait_events` return. Call `waker.wake()` from other threads |
| `window.physical_size()`, `window.scale()` | the size to draw in device pixels, and device pixels per logical pixel. (0, 0) while a window is minimized on Windows: skip the frame (`Renderer::draw` does) |
| `platform.appearance()` | the desktop settings: `dark`, `accent`, `reduced_motion`, `high_contrast`. Cheap. When the user changes one, every window gets `RedrawRequested`: ask again when drawing |
| `window.present(pixels, w, h, stride)` | show a frame of premultiplied `0xAARRGGBB` pixels (the CPU path) |
| `window.set_cursor(CursorIcon)`, `set_title`, `request_redraw` | |
| `window.set_pointer_lock(bool)`, `pointer_locked()` | hide and hold the pointer and get the raw motion of the mouse (`PointerDelta`): see [Pointer lock](#pointer-lock) |
| `window.screen_position()` | the window's top left corner on the screen in device pixels: X11 only (Wayland does not tell; `None`). Screen readers use it |
| `window.raw_handle()` | the native handles for GPU surfaces (`Wayland`, `Xlib`, `Win32`, `AppKit`, `UiKit`, `Web` or `Headless`) |
| `window.is_ready()`, `frame_presented()` | false while a Wayland popup waits for its parent's first frame (do not draw yet); tell the window that a GPU swapchain showed a frame (`rf_app::Renderer` does both for you) |
| `window.set_clipboard_data`, `request_clipboard_data`, `accept_drop`, `start_drag` | other clipboard formats, the primary selection, and drag and drop: see [Clipboard](#clipboard) and [Drag and drop](#drag-and-drop) |

Environment variables: `RF_PLATFORM` (backend), `RF_SCALE` (scale for X11, overrides `Xft.dpi`), `RF_PLATFORM_LOG=1` (log backend activity).
The backends are Wayland and X11 (Linux), Win32 (Windows), AppKit (macOS) and the web (a canvas, WebAssembly). Each system has a page in `docs/platforms` (`linux.md`, `windows.md`, `macos.md`, `web.md`) with how to build, what works and the checks to do by hand. iOS and Android have no backend yet. On a platform you embed in, skip `rf-platform`: give the core input events, and take pixels or a display list out.

**Sizes.** Everything in the UI is in *logical pixels*. A window of `1600 x 1000` logical pixels at scale 2.0 has `3200 x 2000` device pixels. Layout uses the logical size: `needs_render(pw as f32 / scale, ph as f32 / scale)`.

## Transparent windows and materials

A window can let the desktop show through. The OS can also draw a material behind it: the desktop, blurred and tinted.

| item | what it does |
|---|---|
| `WindowDesc { transparent: true, .. }` | pixels with an alpha below 1 show what is behind the window. It cannot be changed later |
| `WindowDesc { material, .. }`, `window.set_material(Material)` | ask for `Material::Blur`, `Mica`, `Acrylic` or `Vibrancy`. `Material::None` asks for nothing. The window must be transparent |
| `window.is_transparent()` | true when the window system can do it |
| `window.material()` | the material the window shows now. It is what the OS gave, not what you asked for |

`rf_app::Renderer` does the drawing part for you. A transparent window starts each frame from nothing, and the pixels are premultiplied alpha. Text is then smoothed in gray, because subpixel text needs an opaque background.

Styles ask for the material and read the answer:

```css
:root { window-material: blur; background-color: #1b2230 }
@media (window-material: any) {
  :root { background-color: #1b223055 }
}
```

The root asks with `window-material`. `rf_app` gives the wish to the window and tells the styles what the window shows. Rules inside `@media (window-material: ...)` hold only for that answer. Use `any` for every material of the OS, a name for one material, and `none` for no material.

So the fallback is plain CSS. Where the OS has no material, the root keeps its opaque background. Panels can still use `backdrop-filter`, which blurs the content of your own window. No app can blur what is behind its window without the OS.

What each system gives:

| system | transparent | material |
|---|---|---|
| Wayland | always | the blur of the compositor, for every material you ask for. It needs `ext-background-effect-v1` or the KDE blur protocol. Without them: none |
| X11 | with a compositing manager and a 32 bit visual | none |
| Windows | with the Direct3D 12 renderer | Windows 11 version 22H2 and later: `Mica` is Mica, every other material is Acrylic. Older versions: none |
| macOS | always | `Vibrancy` is the sidebar material. Every other material is the blur behind the window |
| headless | as asked | none, or what a test injects with `platform.inject_materials` |

Limits:

- On Windows the CPU renderer cannot draw into a transparent window. Such a window shows only what Direct3D 12 presents.
- A material covers the whole window. There is no material for a part of it.
- A compositor may ignore the alpha of a window, for example with its own opacity rules.

Try it with `cargo run --release -p rf-app --example glass`. Pass `mica`, `acrylic`, `vibrancy`, `clear` or `opaque` to see the other cases. The example prints what the window system gave. `RF_RENDER_LOG=1` also prints how the Vulkan swapchain handles alpha.

## One loop for native windows and the web: `rf_app::run`

A loop that you write yourself (`loop { platform.wait_events(..) ... }`)
works on every native system. A browser never lets a program wait, so
such a loop cannot run there. `rf_app::run` takes the parts of one turn
of the loop and runs them on both:

```rust
// from: examples/web_hello/src/main.rs#app
struct App {
    hello: Hello,
    window: Option<AppWindow>,
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Hello renderfi".into(), width: 640, height: 400, app_id: "renderfi.web-hello".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        #[cfg_attr(feature = "bundled-fonts", allow(unused_mut))]
        let mut ui = Hello::ui();
        #[cfg(not(feature = "bundled-fonts"))]
        {
            // the font comes from the page (the web) or from the assets
            // folder of the repository (native); the loop wakes when it is there
            #[cfg(target_arch = "wasm32")]
            ui.set_assets(renderfi::HttpAssets::new());
            #[cfg(not(target_arch = "wasm32"))]
            ui.set_assets(renderfi::DirAssets::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")));
            rf_app::wake_on_assets(&mut ui, platform);
            Hello::load_font(&mut ui);
        }
        self.window = Some(AppWindow::open(platform, &desc, ui, None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = window.event(&event);
        self.hello.take(&mut window.ui, actions);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        if let Some(window) = &mut self.window {
            window.draw();
            // (a file that arrived shows in `asset_events` after the update of a draw)
            #[cfg(not(feature = "bundled-fonts"))]
            if Hello::take_files(&mut window.ui) {
                window.draw();
            }
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App { hello: Hello::default(), window: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
```

(This is the hello app of `examples/web_hello`; the lines under
`bundled-fonts` are for its build that loads its font from the page.)
`Flow::Exit` from `event` or `frame` ends the app (`exit` is called).
`begin` gets the events of a turn first and can take some away or add
some. Natively `run` is the loop and returns at the
end. On the web it returns at once and the page calls the turns: see
[the web](../platforms/web.md). `examples/web_hello`, the showcase and
the game HUD are written this way. Use `renderfi::time::Instant` for the
clock in such an app: `std::time::Instant` does not work in a browser.

A game loop calls `wait_events` in every turn, also while the game is
paused: that call reads the window system's connection (on Wayland, a
loop that stops reading makes the compositor wait, see
[Linux](../platforms/linux.md)). Its timeout is the time to the next
frame, so the loop does not spin. Many pointer moves between two turns come
as one `PointerMoved` (the newest position; `PointerDelta` values add up),
so a key behind them is handled in the same turn. A held key repeats
(`Event::Key { repeat: true }`): a key that opens or closes a menu
should ignore repeats, as the game HUD does. A key that is held to move
(W A S D in the game HUD) needs the key up event too (`pressed: false`),
and the app should let go of all keys when the window loses the keyboard
(`Event::Focused { focused: false }`): else the player keeps walking
after a switch to another window. The game HUD pauses then.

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
| `ImeFinish` | `ImeFinish` |
| `DragEnter`, `DragMove`, `DragLeave`, `Drop` | `DropEnter`, `DropMove`, `DropLeave`, `Drop` (then `rf_app::answer_drag`: see [Drag and drop](#drag-and-drop)) |
| `Clipboard`, `ClipboardData` | the answer to a paste: `clipboard.answer(&mut ui, &event)` (`rf_app::ClipboardHost`, see [Clipboard](#clipboard)) |
| `PointerDelta`, `PointerLockChanged` | no input: for your own view (a camera): see [Pointer lock](#pointer-lock) |
| `Resized`, `RedrawRequested` | no input: draw a frame even if nothing changed |
| `CloseRequested` | quit |

The crate `rf-app` is the glue every window app needs, so apps do not copy it. The modeler, the terminal and the example above use it.

| `rf_app` item | what it does |
|---|---|
| `Renderer::new(&window)` | the GPU renderer of the system on the window's surface (Vulkan on Linux, Direct3D 12 on Windows, Metal on macOS, WebGPU on the web), else the CPU renderer when the build has it (the feature `cpu-renderer`, off by default; without it the app reports that no GPU works). `RF_RENDERER=cpu` forces the CPU one; `vulkan`, `d3d12`, `metal` or `webgpu` asks for one GPU renderer (a kind that the build does not have is skipped). `RendererKind::order` is the rule |
| `renderer.draw(&mut ui, &mut window, pw, ph, scale)` | draw one frame with whichever renderer runs |
| `renderer.name()`, `renderer.gpu()` | a name for logs, and the GPU renderer (for [render targets](drawing.md#render-targets)) when one runs |
| `map_mods(pf::Modifiers)`, `map_button(pf::MouseButton)`, `map_key(&pf::Key)` | window input to UI input. `map_key` gives `None` for keys the UI does not know. A digit or the decimal key of the number pad is `pf::Key::Numpad(c)` (NumLock on); `map_key` makes it `Key::Char(c)`, so an app that wants the number pad for its own shortcuts looks at the window event first |
| `cursor_icon(&Ui) -> pf::CursorIcon` | the `cursor` of the hovered node as a window cursor |
| `auto_close()` | `RF_AUTOCLOSE_MS`: close the app after that long, to check a window without a person |
| `AppWindow::open(&mut platform, &desc, ui, share)`, `event`, `draw` | a window with its own `Ui` and renderer, for apps with [several windows](#several-windows-and-popups) |
| `ClipboardHost`, `has_primary_selection`, `is_edit_key` | copy, cut and paste of the UI through the window's [clipboard](#clipboard). `AppWindow` has one |
| `accessibility`, `update_access`, `AppWindow::access_actions`, `AppWindow::update_access` | the [screen reader](#screen-readers) bridge of the app, the window's place on the screen, copy and paste a screen reader asks for, and one frame per window |
| `answer_drag`, `start_drag_out`, `drag_out_of_window`, `outside`, `encode_image` | [drag and drop](#drag-and-drop) and [clipboard formats](#other-formats-and-the-primary-selection) |

Add `rf-app = { path = "path/to/renderfi/crates/rf-app" }` to your dependencies.

Notes:

- Coordinates are logical pixels from the top left of the window.
- A lone modifier key (Shift alone) has no `Key`. Call `ui.set_modifiers(mods)` for it, so a running drag sees it in `Action::mods`.
- Typed characters come as `Text`, not as `Key`. Shortcuts come as `Key`. Send `Text` only to a text field, or letters typed for a shortcut would be typed twice.
- Keep app shortcuts out of the way of typing: check `ui.editing().is_none()` and `!widgets.popup_open()` first. `widgets.wants_key(&ui, &key, mods)` says it all in one call: it is true while text is typed, and for plain letters while a tree-view has the focus (type-ahead).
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
| `ui.render(w, h, scale) -> Surface`, `render_to_image(target, &ImageOptions)` | the same into a new surface, headless |
| `ui.set_pixel_scale(scale)` | box edges snap to this pixel grid. `render_into` sets it. GPU apps set it before `prepare_frame` |
| `ui.set_subpixel_order(order)` | the color stripes of the screen (`window.subpixel()` knows them), for LCD text: see [Crisp text](css.md#crisp-text). `rf_app::Renderer::draw` sets it |
| `ui.set_text_contrast(c)` | 0 to 1: how much of Chrome's text gamma is used (default 1; 0 is the plain coverage) |
| `ui.now()`, `ui.set_time(secs)`, `ui.use_real_time()` | the clock of transitions, animations and tooltips. A fixed clock makes tests and recordings repeatable |
| `ui.set_present_time(instant)` | the frame made next will be on the screen at this time: the clock shows it until the real time gets there. `rf_app::FrameClock` calls it |

Hover, press and focus changes only restyle. Paint-only changes (colors, opacity, shadows, theme variables) keep the layout. An unchanged frame costs about nothing.

The sleep rule of the loop:

```text
timeout = clock.timeout()  a timer only when nothing paces the window (see below)
        = until tooltip    if widgets.wake_at() is set
        = None (forever)   otherwise
```

There is no timer for animations. The display wakes the loop: see the next section.

## Zoom: Ctrl +, Ctrl -, Ctrl 0

`AppWindow::set_zoom(z)` makes the whole content of a window larger or smaller, as the zoom of a browser does. 1 is 100 %, 1.5 is 150 %. `AppWindow::zoom()` gives it back. In C it is `rfSetWindowZoom(window, zoom)` and `rfGetWindowZoom`.

- **Layout.** The UI is laid out at the window's size divided by the zoom, in CSS px. At 150 % a window 1200 units wide is 800 CSS px wide, so `@media (max-width: ...)` rules see 800.
- **Drawing.** The frame is drawn at the window's scale times the zoom (`AppWindow::css_scale()`), and `@media (resolution)` sees that scale. Text is laid out and rasterized again at the new scale: it stays sharp. It is not a stretched picture.
- **Input.** Pointer, touch, wheel, pinch and drop positions are divided by the zoom before the UI sees them. The input method's caret, the boxes of autofill fields and the screen reader's boxes are multiplied by it before they go to the window. `AppWindow::to_window(x, y)` and `AppWindow::to_css(x, y)` convert points for your own code, for example the anchor of a popup window at a node.
- **Scroll position.** The focused node, or else the content at the top of the scroll container in the middle of the window, stays where it was, as in a browser.
- **Developer tools.** The tools over the app and the frame rate line zoom with it. Tools in their own windows do not.

The zoom is taken in `rf_app::zoom::RANGE` (25 % to 500 %). `rf_app::zoom` also has the steps of the browsers (`STEPS`: 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200 %, with `step_in` and `step_out`) and their keys (`shortcut`). rf-app takes no keys for the zoom itself: the app decides. The showcase takes them before its widgets, so they also work in a text field:

```rust
// from: apps/showcase/src/lib.rs#zoom-keys
        // Ctrl + (or Ctrl =), Ctrl - and Ctrl 0, also in a text field
        if let Some(key) = rf_app::zoom::shortcut(&event) {
            self.set_zoom(ui, key.apply(self.zoom));
            return Vec::new();
        }
```

and gives the zoom to its window:

```rust
// from: apps/showcase/src/app.rs#zoom-effect
        // the window's content larger or smaller (the toolbar's - 100% +
        // and the Ctrl keys): layout, text and input follow. The zoom is
        // kept for the next start, next to the window's place.
        if let Some(zoom) = zoom_to {
            win.set_zoom(zoom);
            if let Some(saved) = win.ui.show.saved() {
                saved.set("zoom", &zoom.to_string());
            }
        }
```

rf-app does not keep the zoom for the next start: the showcase keeps it itself, with `SavedState::set`, and gives it back at the start. Tests: `crates/rf-app/tests/zoom.rs` and `apps/showcase/tests/zoom.rs`.

## The frame clock

A window draws in step with its display. `rf_app::FrameClock` does it (one per window; `AppWindow` has one inside, and `rfRun` and `rfRenderWindow` of the C API use that):

```text
let mut clock = rf_app::FrameClock::new();
loop {
    for event in platform.wait_events(clock.timeout()) {
        if clock.event(window.id(), &event) { continue; }   // Event::Frame, Event::Presented
        // ... input ...
    }
    if clock.begin(&mut window, &mut renderer, &mut ui) {   // may the window draw now?
        let drew = ui.needs_render(w, h);
        if drew { renderer.draw(&mut ui, &mut window, pw, ph, scale)?; }
        clock.end(&mut window, &mut renderer, &ui, drew);   // asks for the next frame while something animates
    }
}
```

| rule | what it means |
|---|---|
| one frame per display frame | at 60, 120, 144 or 240 Hz alike. The window system says when the display takes a frame: Wayland frame callbacks, the X11 Present extension, the swapchain's waitable object on Windows, a display link on macOS (a timer at the refresh rate where there is none) |
| the first frame after a pause starts at once | `begin` is true right away when no frame is on its way to the screen |
| `begin` is false while a frame is on its way | nothing is updated then. Input that comes meanwhile is handled first, and the frame that the display's next frame event starts has all of it |
| animations show the time of their frame | `begin` sets the UI clock to the time the frame will be on the screen (`FrameTime::present`), so motion moves by the same amount every frame |
| a late app does not catch up | after a stall there is one frame, for the next display frame. The animation is where the time is |
| the request comes first | while an animation runs, `end` asks for the next display frame right after the frame, and the platform also takes a shown frame as that request. So every display frame finds a request, and a request that is a little late never halves the frame rate. A timeout of the UI (`Ui::next_frame_in`) that ends within one display frame is not a timer: it waits for the next display frame |
| a short grace | a display frame that finds no request during an animation does not stop the display's events at once: for three display frames (at least 50 ms) a request is answered at once. Then the window is idle |
| idle is idle | nothing animates: no frame events, no timer, no wake-ups |
| a late display does not stop the loop | the loop waits for a frame event only while the display owes one. When the display does not tell its frame in time (a lost frame callback), the platform gives the frame event by itself: after three display frames (at least 20 ms) the first time, then twice as long each time, up to a quarter second (a hidden window gets no frame callbacks: it goes on slowly and costs little). The first frame that the display tells again starts over. So an animation never waits for input |
| frames start late | where the window system reports shown frames (Wayland), a frame starts as late as it still gets into its display frame, so its input is as new as it can be |

`clock.stats()` has the numbers: frames, missed frames, the interval, the latency from input to the screen. With `RF_SHOW_FPS=1` every window shows them in a small line in its corner. The rate is measured over the frames that come one after the other, and only once they span a quarter second (`rf_app::frame_rate`: two frames close together after a pause are no rate); half a second after the last frame the line says `idle (no frames needed)` (an `AppWindow` draws one frame for that; a loop of its own shows it with its next frame). In the profiler they are the lane "frame clock" and the counters `frame interval ms`, `frame work ms`, `frame slack ms`, `input latency ms`, `present error ms` (shown minus predicted) and `frames missed`.

| variable | effect |
|---|---|
| `RF_PRESENT_MODE` | `vsync` (the default: FIFO; with the frame clock one frame per display frame, and never more frames than the display shows), `low-latency` (the newest frame goes out at once; Vulkan mailbox; only the frame clock holds the rate), `immediate` |
| `RF_FRAME_CLOCK` | `timer`: a timer at the refresh rate instead of the display's events. `early`: frames start at the display's frame, never later. `off`: no pacing, a timer of 8 ms while something animates (the loop before the frame clock) |
| `RF_RENDER_THREAD` | `1`: record and present on a render thread (`AppOptions::render_thread`); see [Threads](#threads) |
| `RF_SHOW_FPS` | `1`: the frame rate line |
| `RF_MAX_FPS` | At most this many frames per second while only an animation asks for frames (`AppOptions::max_animation_fps`, `FrameClock::set_max_fps`); input still gets every display frame. On macOS also the display link's rate range and the timer |

Every variable is in [environment variables](environment.md), with the API that does the same from code.

A loop of your own without rf-app asks the window itself: `window.request_frame()` gives a `FrameTime` at once or `None`, and then one `Event::Frame` comes (the hello window in the [README](README.md) does that). In tests the headless backend has a virtual clock: `platform.set_virtual_clock(interval)` and `platform.advance_clock(by)`; nothing sleeps, and every run is the same ([`crates/rf-app/tests/frame_clock.rs`](../../crates/rf-app/tests/frame_clock.rs)). `platform.display_ticker()` moves the clock from another thread, like a real display that ticks while the loop sleeps. A test can check with it that frames follow the display, not input events.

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
| Vulkan | windows on Linux | `rf_vulkan::VulkanRenderer`. Needs a Vulkan 1.3 driver. The library is loaded at run time |
| Direct3D 12 | windows on Windows | `rf_d3d12::D3d12Renderer`. The system libraries are loaded at run time. Without a GPU it uses the software adapter (WARP) |
| Metal | windows on macOS | `rf_metal::MetalRenderer` |
| WebGPU | the canvas of a web page | `rf_webgpu::WebGpuRenderer` |
| CPU (fatmap) | headless PNGs, tests, golden images, machines without a GPU, and the fallback. The feature `cpu-renderer` (off by default) | `ui.render_into` / `ui.render_to_image`. Deterministic on every machine and thread count |

The four GPU renderers share one frame code (`rf_render::gpu`) and have the same methods. A build has one of them: `rf_app::GpuRenderer` is the one of the system. All renderers consume the same display list and blend in sRGB, so screenshots match.

The app picks one when it starts: try the GPU renderer of the system, and use the CPU renderer if it does not start and the build has it (`cpu-renderer`). Without the feature, rf-app prints "no usable GPU, and this build has no CPU renderer ..." and the frames fail. `RF_RENDERER=cpu` forces the CPU renderer.

```text
use rf_app::Renderer;
let mut renderer = Renderer::new(&window); // after the window: it is dropped first
println!("renderer: {}", renderer.name());
renderer.draw(&mut ui, &mut window, pw, ph, scale)?;
```

- The GPU path calls `ui.prepare_frame` and hands the display list to `gpu.present`. The CPU path calls `ui.render_into` and `window.present`.
- Declare the renderer **after** the window, so it is dropped (and its GPU surface freed) first.
- Do not render on every loop turn. Ask `needs_render`, inside `clock.begin` and `clock.end` (see [The frame clock](#the-frame-clock)).
- For 3D views and custom renderers use `renderer.targets()` (it is `RenderTargets`), not `renderer.gpu()`: it also works when the renderer runs on a render thread.
- `Ui::new()` uses one render worker per core for the CPU renderer. `Ui::with_threads(1)` renders on the calling thread.

## Clipboard

Copy, cut and paste work by themselves in text fields, text areas, rich text, the code editor and the data grid. An app with an `AppWindow` (and a C app in `rfRun`) needs no code for it.

How it works: renderfi has no OS code, so a key press does not touch the clipboard. The UI keeps a request (`renderfi::ClipboardRequest`): put this text (and HTML for rich text) on the clipboard, or read the clipboard and give it to me. `rf_app::ClipboardHost` moves the requests to the window and gives the answer back (`Ui::paste`). `AppWindow` has one, and `AppWindow::event` and `AppWindow::draw` use it. An app with a loop of its own keeps one per window, as the `guide_app` listing above does:

- after each event given to the UI: `clipboard.serve(&mut window, &mut ui)`;
- for `Event::Clipboard` and `Event::ClipboardData`: `clipboard.answer(&mut ui, &event)` pastes the text (it gives `None` for data the app asked for itself).

**The keys.** One table (`renderfi::EditKeys`) serves every editable widget:

| | macOS | Windows and Linux |
|---|---|---|
| copy | Cmd+C | Ctrl+C, Ctrl+Insert |
| cut | Cmd+X | Ctrl+X, Shift+Delete |
| paste | Cmd+V | Ctrl+V, Shift+Insert |
| select all | Cmd+A | Ctrl+A |
| undo | Cmd+Z | Ctrl+Z |
| redo | Cmd+Shift+Z, Cmd+Y | Ctrl+Shift+Z, Ctrl+Y |

On Windows and Linux, Super works in place of Ctrl (Super+C, Super+V, Super+X), for desktops that pass these keys to the app. Omarchy (Hyprland) has a copy and paste for all apps on Super+C, Super+V and Super+X: it sends Ctrl+C, Ctrl+V and Ctrl+X (Ctrl+Insert and Shift+Insert in a terminal), sometimes with Super still held. All of these work. `ui.set_edit_keys(EditKeys::Mac)` picks a table by hand (tests check both tables on any OS); `ui.edit_command_of(&key, mods)` looks a key up. A native widget looks keys up with `WidgetCx::edit_command`, so its keys are the same.

**The primary selection** (Linux: X11 and Wayland). `AppWindow` turns it on (`ui.set_primary_selection(true)`). Text selected in a field, the code editor or the page goes to the primary selection once the mouse button is up. A middle click in a text field or the code editor pastes it there.

**The edit menu.** A right click on a text field, a text area or the code editor opens Undo, Redo, Cut, Copy, Paste and Select All (rf-widgets; see [widgets](widgets.md#the-edit-menu)).

**Keeping the keys.** An app that wants the clipboard for itself calls `ui.set_clipboard_keys(false)` (C: `rfSetClipboardKeys(ctx, 0)`). Then fields do nothing with the copy, cut and paste keys, the code editor and the data grid only send their `Copy`, `Cut` and `Paste` events, and the app does the work: `ui.selected_text()` or `ui.copy_selection()` (text and HTML) give the selection, `window.set_clipboard(&text)` stores it, and `window.request_clipboard()` asks for the text, which comes later as `Event::Clipboard { text }`; then `ui.paste(Some(&text), None)`. `rf_app::is_edit_key(&ui, &event)` says when a key press is the focused field's, so not an app shortcut.

Notes:
- `ui.edit_command(EditCommand::Copy)` runs a command on what has the focus, as the menu does (an app's own Edit menu can call it).
- Waiting for a paste never blocks the loop. A big paste (megabytes) goes into a field or the code editor as one step.
- On Wayland, the clipboard takes new data only right after user input (a key press or a click in your window): a copy from a key or the menu is such input.

### Other formats and the primary selection

`MimeData` holds the same data in several formats (MIME types). Other apps pick the one they like best. Text is also offered under the old X11 text names, so every app can paste it.

| call | what it does |
|---|---|
| `window.set_clipboard_data(selection, data)` | put `MimeData` on the clipboard: `MimeData::from_text(t).with_html(h).with_png(png).with_paths(&paths)` |
| `window.request_clipboard_data(selection, &[mimes])` | ask for the first of these formats that is offered. The answer comes as `Event::ClipboardData { selection, data }`; `data` is a `DataItem { mime, bytes }`, or `None` |
| `pf::mime::TEXT`, `HTML`, `PNG`, `URI_LIST` | the common types. Asking for `TEXT` finds any text and gives UTF-8 |
| `item.text()`, `item.paths()`, `item.uris()` | the text, or the files of a `text/uri-list` |
| `rf_app::encode_image(pixels, w, h, format)`, `renderfi::rf_image::decode(&bytes)` | images to and from image files in memory |

`Selection::Primary` is the primary selection of Linux: set it whenever the user selects text, and paste it on a middle click. Wayland (`zwp_primary_selection`) and X11 (`PRIMARY`) have it.

```rust
// from: crates/renderfi/examples/guide_app.rs#clipboard-data
/// Copy in several formats, paste the best one, and the primary selection
/// (Linux: the selected text, pasted with the middle button).
pub fn clipboard_formats() {
    let mut platform = pf::Platform::headless(); // its clipboard is not the desktop's
    let mut window = platform.create_window(&pf::WindowDesc::default()).unwrap();
    let png = rf_app::encode_image(&[0xff4a_8cff; 4], 2, 2, renderfi::rf_image::ImageFormat::Png).unwrap(); // a 2x2 blue image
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
```

## Drag and drop

**Into the window.** Files from a file manager, text or links from a browser, images. In the markup, `on-drop` names the action and `drop-accept` says what the node takes: `files`, `text`, `uri`, `html`, `image` or MIME types (empty: files and text). While a drag is over such a node it matches `:drop-target`, so CSS can show that it takes the drop.

| step | what happens |
|---|---|
| `Event::DragEnter { mimes }`, `DragMove`, `DragLeave` | `rf_app::map_event` makes `Input::DropEnter`, `DropMove`, `DropLeave`. The UI sends `drop-enter` and `drop-leave` to the node under the pointer |
| then `rf_app::answer_drag(&ui, &mut window, &event)` | `window.accept_drop(ui.drop_accept(), Copy)`: accept the format that node takes, or refuse. Without an answer the drop is refused |
| `Event::Drop { data }` | `Input::Drop`: the node gets `drop`. Its payload is the file paths, one per line, or the text. An image (`image/png`, any `image/*`) is decoded on a worker thread into a new named image, and the payload is its name (`drop:1`, `drop:2`, ...): put it in `<image src={...}>` and it shows as soon as it is decoded; `ui.remove_image(name)` when you no longer need it. `ui.drop_data()` has the MIME type and the bytes |

```rust
// from: crates/renderfi/examples/guide_app.rs#drops
const DROP_ZONE: &str = r##"
<box class="app">
  <style>
    .zone { height: 80; border-radius: 6; background-color: var(--rf-panel); align-items: center; justify-content: center }
    .zone:drop-target { background-color: var(--rf-accent) }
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
```

**Inside the app.** A `draggable` node with `drag-data` is a drag source, and the same `on-drop` targets take its data: see [Drag and drop inside the app](markup.md#drag-and-drop-inside-the-app). When such a drag leaves the window, `AppWindow::event` hands it to the system by itself (`rf_app::drag_out_of_window`, for your own loop): the app's other windows, and other apps, then take it as a drop from outside, in its MIME type (and as plain text). The UI's drag ends with `drag-cancel`; `Event::DragEnded` says what the target did (after `Move`, delete the item). `crates/rf-app/tests/drag_windows.rs` drags a card from one window to another this way.

**Out of the window.** A drag that leaves the window can become a drag to other apps (or to another window of yours): when the pointer of a UI drag (`ui.dragging()`) is outside the window (`rf_app::outside`), call `rf_app::start_drag_out(&mut ui, &mut window, data, &[DragAction::Copy], icon)`. It starts the system drag with the `MimeData` and an optional `DragIcon`, and tells the UI that the system has the pointer now (`Input::PointerCancel`, which ends the UI drag with `drag-cancel`). `Event::DragEnded { action }` says what the target did: after `Move`, delete the data; `None` means cancelled. `apps/multiwindow` drags color swatches this way, and the modeler drags outliner rows out as text.

- **The icon** is in device pixels: draw it at `window.scale()` (a 24 px icon is 48 x 48 at scale 2), with the `hotspot` under the pointer. Wayland shows it at its logical size; on X11 it is a small window that follows the pointer.
- **Copy or move**: with several `actions` the user picks with the keys: Shift moves, Ctrl copies, both link (on Wayland the compositor decides the same way). Without a key it is the first action in the list.
- **Large data** (big images) is fine: X11 sends and receives it in steps (INCR), Wayland through a pipe.

The headless backend records these calls for tests: `window.drag_state()` has the last `accept_drop` and `start_drag`, and `platform.inject_drop(window, x, y, &data)` drops data in the format the window accepted.

## Several windows and popups

One `Platform` serves any number of windows. Every event names its window (`event.window()`); close, focus and resize come per window. Give each window its own `Ui`: `rf_app::AppWindow` holds a window, its `Ui` and its renderer, and the renderers of later windows share the first one's GPU device (`Renderer::for_window`, a Vulkan swapchain per window). The loop gives each event to the windows and then draws the ones whose picture changed; idle windows cost nothing.

```rust
// from: crates/renderfi/examples/guide_app.rs#windows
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
```

A popup is a window with `WindowDesc { popup: Some(Popup { parent, anchor, grab }), .. }`: no frame, placed below the `anchor` rectangle of its parent, and flipped or moved by the window system to stay on the monitor under the anchor (Wayland `xdg_popup`, X11 an override-redirect window placed with the RandR monitor list). `apps/multiwindow` (`cargo run --release -p multiwindow`) has a canvas, a tool palette and a right-click popup menu, and moves data between them.

- **Closing.** A press in another of your windows sends `CloseRequested` for the popup (before the press): drop the window then. A press in a sub-menu keeps the menus it came from open. With `grab` the popup takes the keyboard and pointer, and presses in other apps close it too; sub-menus of a grabbing menu grab as well.
- **When to open.** Open a grabbing popup right after the click or key press that asked for it: Wayland refuses a grab later (the popup then works without one). You may open a popup before its parent has drawn: on Wayland it waits for the parent's first frame (`window.is_ready()` is false and `AppWindow::draw` skips it), then `Resized` comes and it draws.
- **Order.** Drop popups before their parent, the newest first (Wayland requires it).

## Pointer lock

A camera that looks around with the mouse, and a drag that must not stop at the screen edge, need how far the mouse moved, not where the pointer is. `window.set_pointer_lock(true)` gives that: the cursor is hidden and held in its place, `PointerMoved` stops, and every move of the mouse comes as `PointerDelta { dx, dy }` (positive to the right and down). `set_pointer_lock(false)` shows the cursor again where it was.

```rust
// from: crates/rf-platform/tests/pointer_lock.rs#fly-camera
/// A camera that looks around while the right mouse button is held.
#[derive(Default)]
struct FlyCamera {
    yaw: f32,
    pitch: f32,
    /// The pointer is locked and turns the camera.
    looking: bool,
}

impl FlyCamera {
    /// Radians per unit of `PointerDelta`. The unit is the system's (mouse
    /// counts on Linux and Windows, points on macOS): let the user set it.
    const SENSITIVITY: f32 = 0.002;

    /// Takes every event of the window. True when the view changed.
    fn event(&mut self, window: &mut Window, event: &Event) -> bool {
        if event.window() != window.id() {
            return false;
        }
        match *event {
            // Lock at the press, free at the release. False from a press:
            // this system cannot lock, so the camera stays as it is.
            Event::PointerButton { button: MouseButton::Right, pressed, .. } => {
                self.looking = window.set_pointer_lock(pressed);
            }
            // No position and no screen edge: only how far the mouse moved.
            Event::PointerDelta { dx, dy, .. } if self.looking => {
                self.yaw += dx * Self::SENSITIVITY;
                self.pitch = (self.pitch - dy * Self::SENSITIVITY).clamp(-1.5, 1.5);
                return true;
            }
            // The window lost the focus, or the system took the pointer
            // back. The release of the button may never come.
            Event::PointerLockChanged { locked: false, .. } => self.looking = false,
            _ => {}
        }
        false
    }
}
```

The same code runs on the headless backend in the tests of `rf-platform` (`tests/pointer_lock.rs`). Try it by hand with `cargo run --release -p rf-platform --example platform_window`: L locks and frees the pointer.

| item | what it does |
|---|---|
| `window.set_pointer_lock(lock) -> bool` | lock or free the pointer. True: locked now (on Wayland: asked for; the compositor confirms). False: this system cannot lock, or the pointer is free |
| `window.pointer_locked()` | true from a lock that returned true until the app or the system ends it |
| `Event::PointerDelta { window, dx, dy }` | the mouse moved while locked. No position, no limit |
| `Event::PointerLockChanged { window, locked }` | the lock changed without a call of yours. `false`: the system ended it (the window lost the focus, the compositor took the pointer back): stop the tool. `true`: Wayland only, the compositor confirmed the lock |

Rules:

- **Lock from a click or a key press in the window.** Windows and macOS only lock the active window; Wayland locks when the window has the focus.
- **A lost focus ends the lock** on every system, with `PointerLockChanged { locked: false }`. The lock does not come back by itself: lock again at the next press.
- **Buttons, the wheel and keys still come** while locked. The `x`, `y` of a button event are the place where the pointer is held.
- **The UI does not see deltas.** `rf_app::map_event` gives no `Input` for them: they are for your own view. If a drag of the UI was running when you lock, end it (`Input::PointerCancel`).
- **The unit of `dx`, `dy` is the system's**, and it is not scaled by the window scale. Multiply by a sensitivity that the user can set.

| system | how | unit of `dx`, `dy` |
|---|---|---|
| Wayland | `zwp_pointer_constraints_v1` (a lock for one focus: `oneshot`) and `zwp_relative_pointer_v1` | counts of the mouse, no pointer acceleration |
| X11 | a pointer grab that holds the pointer in the window, the pointer put back to the middle; XInput2 raw motion | counts of the mouse, no acceleration. Without XInput2: logical pixels, with acceleration |
| Windows | `ClipCursor` on one pixel, raw input (`WM_INPUT`) | counts of the mouse, no acceleration. Device pixels for a tablet or a remote desktop |
| macOS | `CGAssociateMouseAndMouseCursorPosition`, the deltas of the mouse events | points, with the system's acceleration |
| headless | always locks; inject `PointerDelta` | what the test injects |

Limits:

- Wayland: `false` when the compositor lacks one of the two protocols. The lock waits until the window has the focus and the pointer; no deltas come before `PointerLockChanged { locked: true }`. Without `wp_cursor_shape_v1` the cursor stays visible (it still does not move).
- X11: `false` while a menu popup with a grab is open or a drag out runs (they hold the pointer). Tablets that report positions give no useful deltas.
- macOS: `false` unless the window is the key window and the pointer is over it (or a button is held from a press in it). The deltas have the system's acceleration.
- Windows: `false` unless the window has the keyboard focus.
- The headless backend drops an injected `PointerDelta` for a window that is not locked, and an injected `PointerMoved` for one that is. In a test, inject the press first, let the app handle it, then inject the deltas.

## Input methods (IME)

Input methods write Chinese, Japanese, Korean and more. They are off until the focus takes text:

- Each frame: `window.set_ime_allowed(ui.takes_text())`, and before it, while a field takes text, `window.set_text_input(&hints)` with `ui.text_input_hints()`: what the keyboard on the screen should be like (the field's `inputmode`, `enterkeyhint`, `autocapitalize`, `autocorrect`, `spellcheck`, `autocomplete` and `type`; a password field is secure, a text area multi-line). iOS uses it; giving the same hints again costs nothing. rf-app's window does both. It is true while a text field is edited, a `contenteditable` node has the focus, or a native widget that takes text (`NativeWidget::takes_text`: a code editor, not a 3D viewport) has the focus. Pass `Text` events on only then.
- `ui.ime_area()` is the caret rectangle (of the edited text field or `contenteditable` node, or the one a focused native widget gave with `set_ime_area`). Pass it to `window.set_ime_cursor_area(x, y, w, h)` so the candidate list appears next to it.
- A view that takes typed text its own way (a terminal) sets the area with `ui.set_ime_area(Some(rect))`; `ui.ime_area()` gives it while no text field is edited. `vterm` puts its cursor cell there and shows the text being composed over the cells at the cursor, underlined.
- The platform sends `ImePreedit { text }` for text being composed. Pass it as `Input::ImePreedit`. In a text field the composition is part of the text, as on the web: the field's `text`, its `{bind}` signal and `on-change` see it at once, and `Action::composing` is true on those changes (the web's `isComposing`; C: `RfAction.composing`). `ui.is_composing()` says whether a composition is open. An empty text takes it away.
- When the user commits, `Text` comes and takes the place of the composition (a Japanese conversion leaves only the converted word). `ImeFinish` (Android's `finishComposingText`) keeps the composition as typed text: pass it as `Input::ImeFinish`.
- A blur, a press on a button or elsewhere, a move of the caret and a new text from the app end the composition too: its text stays, and `on-change` comes once more with `composing` false, before the click of the button, so a Send button sees the whole word. The input method must then drop its own composition, or it would commit the word a second time: after each frame, when `ui.take_ime_reset()` is true, call `window.reset_ime()` (C: `rfTakeImeReset`). rf-app's window does it.
- Autofill by the system (iOS, Android, the web): when `window.takes_autofill()` is true, call `window.set_autofill(&ui.autofill_form())` after each frame, before `set_ime_allowed`, and give an `Autofill { field, text, selection }` event to the UI as `Input::Autofill { node: NodeId(field), text, selection }` (or `ui.autofill_input`, the same), on the path of your other input, so its actions go where a typed key's go. rf-app's window does both. See [autofill.md](autofill.md#whole-forms-on-ios-android-and-the-web).

## Haptics

`platform.haptic(Haptic::Selection)` plays a short feedback that the user
feels: `Selection` (a picker turned, a toggle switched), `Light`, `Medium`,
`Heavy`, `Soft`, `Rigid` (taps), `Success`, `Warning`, `Error`. iOS plays
them with its feedback generators, Android with `performHapticFeedback`,
macOS on a Force Touch trackpad, the web with `navigator.vibrate`; it
returns false on systems without haptics. Call it at the moment of the
change. C: `rfPlayHaptic(app, &info)` with an `RfHapticInfo` whose
`haptic` is `RF_HAPTIC_SELECTION` (`RF_EMPTY` without haptics). The
headless platform records the calls (`platform.haptic_calls()`), for
tests.

A haptic can also wait for a set time: give a `HapticInfo` with `at`, a
time on the app's clock (`rf_util::time::Instant`). To feel a tap at the
moment a sound is heard, take the time of the sound's engine frame from
rf-audio's `mixer.instant_of(frame)` (docs/audio.md, "The clip player"):

```rust
// from: crates/rf-platform/tests/haptics.rs#haptic-with-sound
/// A tap that the user hears and feels at the same moment. `heard` is
/// when the click's frame reaches the speaker:
/// `mixer.instant_of(frame)` of rf-audio.
fn tap_with_click(platform: &Platform, heard: Option<Instant>) -> bool {
    platform.haptic(HapticInfo { haptic: Haptic::Light, at: heard })
}
```

The haptic plays from the timer closest to that time:

| System | Timer | How close |
|---|---|---|
| Android | a `Handler` of the Java UI thread, which does not draw | about 1 ms |
| The web | `setTimeout` | a few ms while the page is not busy |
| iOS, macOS, headless | the app's loop: `wait_events` ends at the haptic's time and plays it | about 1 ms while the loop waits; a frame that is drawn at that time makes it late by the rest of that frame's work |

UIKit and AppKit play haptics only on the main thread, which also draws, so
on iOS a busy frame can delay a haptic. The taptic engine adds its own
delay when it sleeps: call `prepare_haptic` first (below). In C,
`RfHapticInfo.delayNs` plays the haptic that long after the call (0: now).

On iOS the first haptic of a kind can come late: the taptic engine must
wake first. `platform.prepare_haptic(Haptic::Selection)` wakes it for a few
seconds and keeps the generator of that kind. Call it a moment before the
haptic may play: when a picker opens, when a question shows. It is cheap,
and a second call does no harm. It returns false on other systems, which
have nothing to get ready. C: `rfPrepareHaptic(app, RF_HAPTIC_SELECTION)`
(`RF_EMPTY` there).

## Screen readers

`rf_app::accessibility(&platform, name)` connects the accessibility tree to the screen reader of the OS:

| OS | API | Screen readers | Turns on |
|---|---|---|---|
| Linux | AT-SPI2 over D-Bus | Orca | when the AT-SPI bus says a screen reader runs (`org.a11y.Status`), also when Orca starts after the app |
| Windows | UI Automation | Narrator, NVDA, JAWS | at the first `WM_GETOBJECT` from UI Automation |
| macOS | NSAccessibility | VoiceOver | at the first question to the window's content view |
| Web | a hidden copy of the tree in the page, with ARIA roles | the browser's screen reader | when the user presses the hidden "Turn on screen reader support" button, or with the loader option `accessibility: "on"` (see [web](../platforms/web.md)) |

- It is **off until a screen reader asks**. While off, `access.update` is one atomic load and no tree is built. `RF_ACCESSIBILITY=1` turns it on anyway (for tools like Accerciser), `RF_ACCESSIBILITY=0` turns it off.
- On Linux all D-Bus work runs on its own threads. On Windows, macOS and the web the questions come on the UI thread and are answered from the last tree that was sent; the UI is never asked.
- Windows and macOS answer through the OS window: `rf_app::update_access` (and `AppWindow::update_access`) give it with `access.set_native(..)`. A loop of your own calls `access.set_native(rf_app::native_window(&window))` each turn.
- Three calls in the loop (the `app` listing above has them): `access.set_window(title, focused)` on `Event::Focused`; `access.actions(&mut ui)` gives what the screen reader asked for as normal actions, so handle them like input (with widgets: `widgets.handle_all` first); `rf_app::update_access(&mut access, &window, &ui, drew)` after each turn (it is `access.update` plus the window's place on the screen). While a screen reader runs, it sends the tree after drawn frames, and only the changes are announced (focus, names, descriptions, values, states, text, caret, added and removed nodes).
- **Live regions.** A node with the role `status` or `log` is read out when its text changes, after what the screen reader is saying; `alert` cuts in. Toasts of rf-widgets are `status` (`alert` for warnings and errors), so "File saved" is said without moving the focus.
- What a screen reader can ask for: open and close (a tree item, a combo box), step a slider or number field up and down (as the arrow keys), scroll a node into view, press and toggle (`Ui::activate(node)` is that click: the node gets the focus and its `on-click` action comes back), focus, set a field's text, move the caret or the selection (`Ui::select_text`), insert and delete text, set a slider's or number field's value (an action with the event `set-value` for the node's `on-key` handler: rf-widgets sets the value and sends `on-change`), and copy, cut and paste. Copy, cut and paste select the text and run as edit commands of the UI, as the keys do: the window's clipboard serves them (`clipboard.serve` in a loop of your own). With the UI's clipboard keys off (`Ui::set_clipboard_keys(false)`) they come as an action named `rf_access::CLIPBOARD` (event `copy`, `cut` or `paste`) for the app. Each request is input to the UI, `Input::Access`: `AppWindow::access_actions` gives it to `WindowUi::input` and returns what that returned, so an app that takes its actions in `input` gets a screen reader's press there too. With a loop of your own, `bridge.window(key).requests()` gives the requests to pass on that way (`bridge.actions(&mut ui)` gives them to the `Ui` itself).
- What the screen reader gets comes from the same tree as `ui.dump_accessibility()`: roles, `label`, `value-text`, `checked`, `expanded`, `selected`, `level`, relations (`labelled-by`, `described-by`, `controls`, and radio groups), tables (`row-count`, `col-count`, `row-index`, `col-index`), and the `on-click` handlers as actions. So the markup rules in [accessibility attributes](markup.md#accessibility-attributes) are all you need. The data grid and the tree-view with columns are tables; a node with the role `terminal` is a text with a caret (vterm).
- **Text fields and password managers.** A text field (`input`, `textarea`) gives its role, its name (its `label`, a `<label for>`, or the text just before it), its text as the value, whether it can be changed (not `disabled`, not `readonly`) and a way to set its text: the Value pattern on Windows, EditableText on Linux, `setAccessibilityValue` on macOS. A field with `password` (`<input type="password">`) is a password field there: UI Automation's `IsPassword`, the AT-SPI role `password text`, the AX subrole `AXSecureTextField`, and an `<input type="password">` in the web copy. Its value is one dot per character, never the text, and it cannot be copied or cut through accessibility. This is how password managers that fill other apps (1Password, Bitwarden, KeePassXC's auto-type) find the fields. A text set this way works as a paste over the whole text: the field's `on-change` action comes as for typing, `max-length` and `readonly` hold, and one undo takes it back.
- Text: each character has its box from the glyphs, lines are the lines as drawn (also where text wraps), and the screen reader can ask which character is at a point.
- Positions: on X11 they are screen positions (in device pixels). Wayland does not tell a window where it is, so there they are relative to the window.
- During animations (frames without input) at most `Options::snapshots_per_second` trees go out (10 by default); after input the next one goes at once.
- The parts a [native widget](native-widgets.md) describes are objects too. Their actions come to the widget as `Event::AccessAction`; what the widget emits comes back from `access.actions`. `AccessBuilder::table` and `cell` make a widget's parts a table.
- **Several windows, one app.** Keep one bridge for the app; each window is one frame in it. With rf-app's `AppWindow`: `w.access_actions(&mut access)` (handle them like `w.event`), `w.update_access(&mut access, drew)` after `w.draw()`, and `w.close_access(&mut access)` when it closes. Without it: `access.window(key)` has the same calls for any window key. The multiwindow example does this.
- **Try it.** Start the screen reader (Orca: `orca` or Super+Alt+S in GNOME; Narrator: Ctrl+Win+Enter; VoiceOver: Cmd+F5), then the app: the bridge starts by itself. Without one, `RF_ACCESSIBILITY=1` turns it on for tools like Accerciser. The checks to do by hand on each OS are in [screen reader tests](../screen-reader-tests.md).

## Desktop services

`rf-services` gives apps the system's file dialogs, notifications, single instance, URL schemes, "open with the default app" and the share sheet. It has one async API: a call starts the work and returns a `RequestId`, and the answer comes later as an `Event` from `services.take_events()`. Nothing blocks the UI thread, and nothing runs until a service is first used.

- `rf_app::services(&platform, Options::new(app_id, name))` makes the services and connects their answers to the platform `Waker`, so a sleeping `wait_events` wakes up. Handle `services.take_events()` in each turn of the loop.
- **File dialogs**: `services.open_files(&dialog)`, `save_file`, `choose_folder`. A `FileDialog` has a title, filters (`.filter("Images", &["*.png", "*.jpg"])`), a start folder, a suggested name (save), `multiple()` and a parent window (`rf_app::parent_window(&window)`: on Linux it is `window.export_handle()`, `x11:<id>` or on Wayland a `wayland:<handle>` exported through xdg-foreign, so the dialog sits on your window). The answer is `Event::Files { request, paths }`; `paths` is empty when the user cancelled.
- **Notifications**: `services.notify(&Notification::new(title, body).icon(name).action(id, label))`. A click gives `Event::NotificationAction` with the action `"default"`, a button gives its id; `Event::NotificationClosed` when it goes. `services.close_notification(id)` takes it away.
- **Open a URL or file** with the default app: `services.open_url(url)`, `services.open_path(path)`. Only the schemes in `Options::allowed_schemes` are opened (`http`, `https`, `mailto` and `file` by default); others fail at once.
- **Share** text, a link or files with another app (the web's `navigator.share`): `services.share(&Share::new().title(t).text(x).url(u).file(path))`. The answer is `Event::Shared` when the system's share sheet was shown; it does not say whether the user shared, because Android's chooser does not tell. Only iOS, Android and browsers with `navigator.share` have a share sheet: `rf_services::can_share()` says so, and elsewhere the answer is `Event::Failed`. On the web a cancel is `Event::Failed` too. In C: `rfShare` with an `RfShareInfo` (the files one per line), answered by `RF_APP_EVENT_SHARED`, and `rfCanShare`.
- **Logins and secrets** (the feature `credentials`): `credentials::SystemStore` keeps the app's logins and tokens in the system's store, and `services.pick_password(parent)` shows the system's password picker; the answer is `Event::Password`. See [credentials.md](credentials.md).

```rust
// from: crates/rf-services/examples/services.rs#services
/// The parts of a notes app that use desktop services.
pub struct Notes {
    pub services: Services,
    open: Option<RequestId>,
    saved: Option<(RequestId, PathBuf)>,
    /// What the app opened, for the tests.
    pub opened: Vec<String>,
}

impl Notes {
    pub fn new(services: Services) -> Notes {
        Notes { services, open: None, saved: None, opened: Vec::new() }
    }

    /// File > Open…: the answer comes later, as an event.
    pub fn open_dialog(&mut self) {
        let dialog = FileDialog::new("Open a note").filter("Notes", &["*.txt", "*.md"]).filter("All files", &["*"]).multiple();
        self.open = Some(self.services.open_files(&dialog));
    }

    /// After File > Save: say so, with a button that shows the folder.
    pub fn saved(&mut self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let id = self.services.notify(&Notification::new("Note saved", &name).icon("document-save").action("show", "Show folder"));
        self.saved = Some((id, path));
    }

    /// Each turn of the event loop. Returns true when something happened.
    pub fn events(&mut self) -> bool {
        let events = self.services.take_events();
        for e in &events {
            match e {
                Event::Files { request, paths } if Some(*request) == self.open => {
                    // empty when the dialog was cancelled
                    self.opened.extend(paths.iter().map(|p| p.display().to_string()));
                }
                Event::NotificationAction { request, action } if action == "show" && self.saved.as_ref().is_some_and(|s| s.0 == *request) => {
                    let folder = self.saved.as_ref().and_then(|s| s.1.parent()).map(PathBuf::from).unwrap_or_default();
                    if let Err(e) = self.services.open_path(&folder) {
                        eprintln!("cannot open {}: {e}", folder.display());
                    }
                }
                // a second launch, a notes:// link or a file from the file manager
                Event::Launch(launch) => self.opened.extend(launch.urls.iter().cloned()),
                Event::Failed { error, .. } => eprintln!("{error}"),
                _ => {}
            }
        }
        !events.is_empty()
    }
}
```

A share menu item shows only where the system can share:

```rust
// from: crates/rf-services/examples/services.rs#share
/// Share…: the note as a file, with its name as the text. Where the system
/// has no share sheet (the desktop), the app hides the menu item.
pub fn share_note(services: &mut Services, path: &Path) -> Option<RequestId> {
    if !rf_services::can_share() {
        return None;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // the answer: Event::Shared when the sheet was shown, or Event::Failed
    Some(services.share(&Share::new().title("A note").text(&name).file(path)))
}
```

**Single instance.** Call `services.single_instance()` first thing in `main`, before opening a window. The first instance gets `Claim::Primary(launch)` with its own arguments. A later launch gets `Claim::Forwarded`: its arguments and working folder went to the first instance, which receives them as `Event::Launch`, and it should exit. Make the services before the platform, and connect them later with `rf_app::wake_services(&mut services, &platform)`.

```rust
// from: crates/rf-services/examples/services.rs#single-instance
    let mut options = Options::new("org.example.Notes", "Notes");
    options.url_schemes = vec!["notes".into()];
    let mut services = Services::new(options);
    // first thing: is the app running already?
    let launch = match services.single_instance() {
        Ok(Claim::Primary(launch)) => launch,
        Ok(Claim::Forwarded) => return, // the running instance got our arguments
        Err(e) => {
            eprintln!("single instance: {e}");
            Launch::current(&services.options().url_schemes)
        }
    };
    // with rf-platform: let waker = platform.waker(); services.set_waker(move || waker.wake());
```

**URL schemes and file types.** `rf_services::register(&registration)` makes the app the handler of `notes://` links and `.note` files for the current user; `unregister` takes it back. It writes only when the app calls it (from an installer or a settings switch). On Linux it writes a `.desktop` file and `mimeapps.list` entries, on Windows registry keys under `HKEY_CURRENT_USER`; on macOS the bundle's `Info.plist` declares them (see the `rf_services::register` docs). The URLs come back in `Launch::urls`, on the first launch and in `Event::Launch` for later ones.

```rust
// from: crates/rf-services/examples/services.rs#register
    if std::env::args().any(|a| a == "--register" || a == "--unregister") {
        let mut r = Registration::new("org.example.Notes", "Notes");
        r.schemes = vec!["notes".into()];
        r.file_types = vec![FileType { mime: "application/x-example-note".into(), extensions: vec!["note".into()], description: "Note".into() }];
        let done = if std::env::args().any(|a| a == "--register") { rf_services::register(&r) } else { rf_services::unregister(&r) };
        if let Err(e) = done {
            eprintln!("{e}");
        }
        return;
    }
```

| | Linux | Windows | macOS |
|---|---|---|---|
| dialogs | xdg-desktop-portal | `IFileOpenDialog`, `IFileSaveDialog` | `NSOpenPanel`, `NSSavePanel` (a sheet) |
| notifications | `org.freedesktop.Notifications` (the portal in Flatpak) | tray balloon, no buttons | `UNUserNotificationCenter` (needs an app bundle) |
| single instance | unix socket in `$XDG_RUNTIME_DIR` | named mutex and pipe | the bundle; the unix socket outside one |
| open a URL | portal `OpenURI`, else `xdg-open` | `ShellExecuteW` | `NSWorkspace` |
| share | no | no | no |

| | iOS | Android | the web |
|---|---|---|---|
| open dialog | the document picker; the files come as copies | the system's document picker (`ACTION_OPEN_DOCUMENT`); the files come as copies in the app's cache | `<input type="file">`; `blob:` URLs |
| save dialog | none: a path in the app's Documents folder | none: a path in the app's Documents folder (`$HOME/Documents`) | none: `rf_services::write_file` downloads |
| choose a folder | the document picker | fails: Android gives a `content://` tree, not a path | fails |
| notifications | `UNUserNotificationCenter` | `NotificationManager`; Android 13 and later asks for the permission at the first one | fail |
| open a URL | `UIApplication` | `ACTION_VIEW`; a file of the app as a `content://` URL of its own provider (only files in the app's folders, no folders) | a new tab |
| share | `UIActivityViewController` (a popover on an iPad) | `ACTION_SEND` through the chooser; files of the app's folders | `navigator.share` |

The modeler uses it: File > Open… and File > Save show the system's dialogs, and a notification after saving has a button that opens the folder.

## Threads

- **The render thread** (optional: `AppOptions { render_thread: true, .. }` for `AppWindow::open_with`, `Renderer::with_options` for a loop of your own, or `RF_RENDER_THREAD=1`). The UI thread makes the display list and hands the frame over as one owned packet; the GPU work and the present (or the CPU rasterizer) run on the other thread. The rules, in full in [`rf_app::render_thread`](../../crates/rf-app/src/render_thread.rs):
  - the UI thread may be one frame ahead, not more (`renderer.busy()`; the frame clock waits);
  - render targets and custom renderers run on the render thread: ask through `renderer.targets()`. A custom renderer is a `Send` closure; it gets the backend's pass and what it captured, and must not touch the `Ui`;
  - the window stays on the UI thread; CPU pixels come back and are shown there;
  - another window of the app gets a GPU device of its own;
  - on the headless backend the same packets run on the calling thread, so tests are the same every time.
  It is off by default: on the machines measured so far it changes the latency by nothing (the UI thread's part of a GPU frame is small). Turn it on when the renderer's part of a frame is large (a big CPU-rendered window, heavy custom renderers).
- **The owner thread** is the thread that made the `Ui`. Keep the `Ui`, the platform and the renderer there. Reads (`get`, `layout`, `find`) are on this thread only.
- **Other threads** change the UI through queues. Changes are applied in order, at the next `ui.update` (a frame boundary).
  - `ui.remote()` gives a `Remote` (`Clone + Send + Sync`). `remote.transaction()` makes a `Transaction`: `create`, `set`, `append_child`, `insert_child`, `detach`, `destroy`, `set_root`. `commit()` queues all of it as one unit, so no frame shows half a panel. A node's handle is valid as soon as `create` returns, even before it exists. A `Remote` sees every type registered so far, also those registered at runtime (`remote.find_type(name)`, `remote.registry()`); registering is for the owner thread.
  - `ui.signal_sender()` gives a `SignalSender` (`Clone + Send`) with `set(path, value)`, `set_list(path, rows)` and `write(ops)` for several writes as one step. It wakes the loop itself when the app's loop is rf-app's (`ui.set_signal_waker` for a loop of your own). See [state](state.md#threads).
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
/// `SignalSender` and `Remote` queue their changes, and the next `Ui::update`
/// on the UI thread applies them in order. `wake` makes a sleeping event
/// loop run that update (with rf-platform: `platform.waker()`).
pub fn spawn_worker(ui: &Ui, log: NodeId, wake: impl Fn() + Send + 'static) -> std::thread::JoinHandle<()> {
    let data = ui.signal_sender();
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

## Bigger examples

- `apps/modeler`: a 3D editor with docking, menus, number fields, a timeline and four 3D views (GPU render targets). Its UI is in `examples/modeler`.
- `apps/vterm`, `crates/rf-terminal` and `crates/rf-term`: a terminal emulator. `rf-term` has no dependencies and knows nothing about drawing (parser, screen with reflow, keys with the kitty keyboard protocol, selection, a pty, the terminfo entry). `rf-terminal` is the `terminal` widget that any app can use ([terminal.md](terminal.md)): it shows the screen with renderfi nodes and a canvas per row, and takes the input. `vterm` is a thin app around one `<terminal command="$SHELL">`: the window, the clipboard, the user's font and colors. It is a good example of a custom view with a lot of changing content, of the clipboard and of input methods. See [Terminal features](#terminal-features).

## Fonts and lines in the terminal

`vterm` uses the system's monospace font, as other terminals do: the family is `VTERM_FONT`, else `monospace`, found with `fc-match` (or by file name in the usual font folders), and it becomes the UI's mono fonts; the bundled Noto Sans Mono is the last fallback. The size is in points, like ghostty: `VTERM_FONT_SIZE` (default 9; px = pt * 96 / 72, times the screen scale), given to the terminal as `--rf-term-font-size`. In other apps the terminal's font is its CSS `font-family` and `font-size` ([terminal.md](terminal.md#css)). The cell is the advance of `M` and the font's ascent + descent + line gap, each rounded to whole device pixels (JetBrains Mono at 9 pt: 7 x 16 pixels at scale 1). Bold and italic text use the family's bold and italic files (`FontSet::mono_bold`, `mono_italic`, `mono_bold_italic`, picked by `font-weight` and `font-style`).

Box drawing (U+2500..257F), block elements, Powerline separators (U+E0B0..E0BF) and braille are drawn as shapes on a `canvas` per row, snapped to device pixels, so lines join with no gaps between cells and rows at any scale. Underlines of every style and strikethrough are drawn on the same canvas. Icons from Nerd Fonts (private use characters) are one cell wide, or two when a space follows.

## Images in the terminal

`vterm` shows images that programs print, in all three common protocols, at full device resolution:

- **kitty graphics protocol** (`ESC _G ... ESC \`): PNG and any other format rf-image reads (`f=100`: JPEG, QOI, BMP, ...), raw RGB and RGBA (`f=24`, `f=32`), chunks (`m=1`), ids and numbers, placements with cell sizes, source rectangles, pixel offsets and z-index (under the text or even under cell backgrounds), `C=1`, delete commands and replies. Data comes inline, from a file (`t=f`), a temporary file (`t=t`, deleted after reading) or shared memory (`t=s`, the fastest path).
- **iTerm2 inline images** (`OSC 1337 ; File=...`, also the multipart form): any rf-image format, with `width` and `height` in cells, pixels, percent or `auto`.
- **sixel** (`DCS q`): decoded while it is parsed.

Compression: kitty's `o=z` (zlib) works with every format and transfer path; it is inflated by rf-image's inflate on a worker thread. iTerm2 and sixel have no compression of their own; compressed formats (PNG, JPEG, QOI) are the way to send less there.

The terminal reports its real cell size in device pixels (the pty's pixel size, and `CSI 14 t` / `CSI 16 t` / `CSI 18 t`), so a program that sizes images in pixels gets them 1:1 on the screen, crisp on HiDPI. Images are decoded off the UI thread (`Ui::load_image_async`), scroll with the text into the history, have no nodes while they are off the screen, and all of them together stay under a memory budget (320 MB, the oldest go first). A 3840x2160 PNG sent through the kitty protocol takes about 20 ms of parsing on the UI thread (spread over frames) and 90 ms of decoding on a worker; raw RGBA in shared memory shows in about 11 ms (`cargo run --release -p vterm --example images_bench`).

To try it, run `cargo run --release -p vterm` and then, in its shell, any of:

```sh
kitten icat photo.png          # kitty (kitty's own tool)
timg -pk photo.jpg             # kitty protocol; -pi for iTerm2, -ps for sixel
chafa -f kitty photo.png       # or -f iterm, -f sixels
img2sixel photo.png            # sixel (libsixel)
imgcat photo.png               # iTerm2's script
viu photo.png                  # picks the kitty protocol
```

Without a window, `cargo run --release -p vterm --example headless` writes `out/vterm-images.png` with one image per protocol.

**Unicode placeholders** (kitty's `U=1`, for images inside tmux): the program makes a virtual placement of `c x r` cells, then prints U+10EEEE with its image id as the text color and row and column diacritics. rf-term keeps the diacritics with the cell, and vterm draws the matching part of the image in those cells, wherever tmux moves them. `kitten icat --unicode-placeholder photo.png` (inside tmux: `tmux set -g allow-passthrough on`) shows it.

## Terminal features

`vterm` aims to be a daily terminal. What it does beyond plain text, and how to try each:

| feature | how to try it |
|---|---|
| **Reflow on resize.** Lines that wrapped are wrapped again at the new width, in the screen and the history; the cursor, the saved cursor and image anchors stay on their text; hard line ends stay. The alternate screen (vim, htop) is not reflowed: the program redraws it | `seq -s ' ' 1 200`, then make the window narrower and wider |
| **Selection.** Drag selects cells, a double click a word (letters, digits and `-_./~:@%+?=&#`, so paths and URLs select whole; `VTERM_WORD_CHARS` changes the set), a triple click a line (a wrapped line counts as one), Alt+drag a rectangle, Shift+click extends. When the program uses the mouse, hold Shift to select (xterm's rule) | `ls -l`, then double click a file name; Ctrl+Shift+C copies |
| **OSC 52 clipboard.** Programs (tmux, neovim over ssh) can set the clipboard, up to 1 MB. Reading it is off by default, because a program could read secrets; `VTERM_CLIPBOARD_READ=1` turns it on, `VTERM_CLIPBOARD_WRITE=0` turns writing off | `printf '\e]52;c;%s\a' $(printf hello \| base64)`, then paste; in tmux `set -g set-clipboard on` |
| **Hyperlinks.** OSC 8 links are underlined under the mouse; with Ctrl held, URLs in the text too. Ctrl+click opens the link with `xdg-open`: only `http`, `https`, `file` and `mailto` links, started without a shell. `VTERM_OPEN_LINKS=0` turns it off | `ls --hyperlink=auto`, `printf '\e]8;;https://example.com\e\\link\e]8;;\e\\\n'` |
| **Kitty keyboard protocol.** Programs that ask for it (`CSI > flags u`) get unambiguous keys: Ctrl+I is not Tab, Escape is not the start of a sequence, all modifiers (Super too) on all keys, key release events if asked. The legacy xterm encoding stays the default | `nvim` and `hx` turn it on by themselves; `kitten show-key -m kitty` shows the codes |
| **Input methods.** The text being composed shows at the cursor, underlined, and the candidate window opens at the cursor cell | Fcitx5 or IBus with a Chinese or Japanese input method |
| **Styled underlines** (`CSI 4:1..5 m`: single, double, curly, dotted, dashed) in their own color (`CSI 58`), drawn as shapes like box drawing | `printf '\e[4:3;58:2::255:0:0mcurly\e[0m\n'`; neovim's spell check |
| **Synchronized output** (`CSI ? 2026 h` .. `l`): the picture is held while the program draws a frame, for at most 150 ms, so full-screen programs never show half a frame | neovim and tmux use it on their own |
| **Terminal identity.** `TERM=rf-term` once its terminfo entry is installed (else `xterm-256color`), `COLORTERM=truecolor`, `TERM_PROGRAM=vterm`. The entry is xterm-256color plus truecolor (`Tc`, `RGB`), styled underlines (`Smulx`, `Setulc`), `Sync`, bracketed paste and focus events. Queries are answered: XTVERSION (`CSI > q`, with "kitty graphics" in the name, which timg looks for), DA1 with sixel, DECRQM, DECRQSS, OSC 10/11/12 colors, XTSMGRAPHICS, the kitty keyboard flags | `vterm --install-terminfo` (runs `tic -x -o ~/.terminfo`), then `infocmp rf-term` |

Writes to the pty go through a thread of their own (`Pty::writer`), so pasting megabytes never blocks the window; bracketed paste (`CSI ? 2004 h`) wraps it as before.

Nothing here reaches the platform directly. The widget sends **actions** (`term.title`, `term.link`, `term.clipboard-write`, `term.clipboard-read`, `term.exit`; see [terminal.md](terminal.md#the-actions)), and vterm carries them out with `rf-platform`; the user's copy and paste go through the UI's clipboard requests, which rf-app serves. vterm's tests drive the widget's session (`rf_terminal::Session`, `vterm::Vterm`) and give answers by hand (`Vterm::clipboard_text`), so they never touch the real clipboard and never open a link.
