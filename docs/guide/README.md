# renderfi developer guide

renderfi is a UI library for Rust, with a stable C API. It draws fast UI on the GPU (Vulkan, Direct3D 12, Metal, WebGPU) or on the CPU. It runs on Linux, Windows, macOS, iOS, Android and the web, and it can be used instead of Electron to build desktop and mobile apps: panels, forms, lists, menus, docking, rich text, vector graphics and 3D views.

You write the UI as **markup and CSS** (an HTML and CSS subset), or build it from code with the same node API. Your app logic stays in your own language. Events need no callbacks: **input goes in, named actions come out**, and your loop reads them each frame. (The UI calls your code only where you ask it to: native widgets, plugins, providers.)

This guide is written for an AI model that builds apps with renderfi, and for human developers. Everything in it is tested: the code runs, and the markup and CSS load without warnings.

## The model in six lines

1. A UI is a **tree of nodes** (`box`, `text`, `input`, `svg`, `image`, `canvas`, and widgets). Each node has typed **properties**.
2. **Markup** builds the tree. **CSS** styles it (flexbox, grid, variables for themes, transitions, animations).
3. **Signals** hold the state by name. Markup reads them in braces (`<text>Hello {user.name}</text>`, `class={done ? "done" : ""}`, `<repeat each={files}>`). The app calls `ui.set_data`, and only the readers of that signal change.
4. **Actions**: `on-click="file.save"` in the markup. The app calls `ui.input(event)` and gets `Action { name: "file.save", .. }` back, then decides what to do.
5. **Widgets** (`rf-widgets`): select, slider, number field, checkbox, color picker, menus, tooltips, docking.
6. A **frame** is `update` (styles and layout) and, only if the picture changed, a draw. An idle app does no work.

## Quick start

renderfi is not on crates.io. Use path dependencies. A default build
draws with the GPU only (Vulkan, Direct3D 12, Metal or WebGPU). The CPU
renderer draws pictures without a window or a GPU (the first two examples
below, tests, machines without a GPU). It is the Cargo feature
`cpu-renderer`, and it needs fatmap, which you fetch once:

```sh
sh scripts/bootstrap.sh                # fatmap, for the feature cpu-renderer and the tests (Windows cmd: scripts\bootstrap.cmd)
```

```toml
[dependencies]
renderfi = { path = "path/to/renderfi/crates/renderfi", features = ["cpu-renderer"] } # cpu-renderer: pictures without a GPU (optional)
rf-widgets = { path = "path/to/renderfi/crates/rf-widgets" }   # forms, menus, docking (optional)
rf-platform = { path = "path/to/renderfi/crates/rf-platform" } # a window (optional)
rf-vulkan = { path = "path/to/renderfi/crates/rf-vulkan" }     # the GPU renderer on Linux (optional; rf-app brings the one of each system)
rf-app = { path = "path/to/renderfi/crates/rf-app" }           # window glue: the GPU renderer of the system (the CPU one with cpu-renderer), key and button mapping (optional)
rf-app-kit = { path = "path/to/renderfi/crates/rf-app-kit" }   # undo and redo, form validation (optional)
```

### 1. A PNG, with no window

Load markup, lay it out, write a picture. This is also how you test a UI, and how an AI checks its own work.

```rust
// from: crates/renderfi/examples/guide_hello.rs#hello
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
```

Run it: `cargo run --release -p renderfi --example guide_hello`. It writes `out/guide/hello.png` and prints the layout as text.

### 2. A window

The app loop is yours. The window is `rf-platform`. This one uses the CPU renderer (the feature `cpu-renderer`). [The app loop](app-loop.md) adds the GPU renderers, widgets, the clipboard and input methods.

```rust
// from: crates/renderfi/examples/guide_hello.rs#window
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
```

Run it: `cargo run --release -p renderfi --example guide_hello -- window`. Click the button: the app gets the action `hello` and changes the bound text `msg`.

## How-to guides

Short pages for one task each, step by step, with one tested example. Each has "Goal", "Steps", "Check it works" and "Common mistakes". The reference pages below have the full tables.

| how-to | example |
|---|---|
| [Start your own app in its own repository](howto-own-app-repository.md) | `templates/app` |
| [Choose: component, composite or native widget](howto-choose-widget-kind.md) | the decision table |
| [Make a reusable component in markup](howto-markup-component.md) | `templates/app/assets/components.rfml` |
| [Make a CSS-aware native widget](howto-css-aware-native-widget.md) (Rust, C++) | `templates/app/src/dial.rs`, `examples/cpp/dial.cpp` |
| [Style a built-in widget or skin it](howto-style-a-widget.md) | `crates/rf-widgets/skins` |
| [Build a UI in code, without markup](howto-ui-without-markup.md) (Rust, C++, Python) | `crates/renderfi/examples/guide_code_only.rs`, `examples/cpp/code_only.cpp` |
| [Ship a widget as a plugin from its own repository](howto-plugin-repository.md) | `templates/plugin` |
| [Port a web app again when it changes](howto-port-by-diff.md) (capture, convert, compare) | `tools/rf-port` |
| [Port React Query (TanStack Query) hooks](howto-query.md): `useQuery`, `useMutation` with optimistic updates and rollback, `useInfiniteQuery`, invalidation, a persisted cache | `crates/rf-query/tests/screen.rs` |

## The guide

| page | read it when you need |
|---|---|
| [start-here.md](start-here.md) | start here: your app has state, lists, observers, timers, network, storage, dates, routes, forms, animation, gestures, drag and drop, tests; one table says which crate, function or markup does each, and which page says more |
| [markup.md](markup.md) | every node type and attribute, data binding, `repeat`, events and the actions model, gestures, touch and pens |
| [showcase.md](showcase.md) | the showcase app: every CSS animation, transition and effect, live, with its CSS to edit; how to add a demo |
| [css.md](css.md) | every selector, property and value form, `calc`, `var`, `@media` and `matchMedia`, Grid and subgrid, anchor positioning, writing modes, transitions, keyframes, scroll-driven animations, and what is not supported |
| [porting-from-the-web.md](porting-from-the-web.md) | the HTML preset (`div`, `p`, `h1`, `a`, `ul`, `table` as elements), a web page and its renderfi version side by side, what differs from a browser |
| [autofill.md](autofill.md) | HTML `autocomplete`: what each field name becomes on iOS and Android, whole forms there and on the web (saved logins, "Save password?", `finish_autofill`), the desktop store that remembers what the user typed, `:autofill`, the macOS contact card |
| [state.md](state.md) | state with signals: expressions in markup, computed signals, two-way `bind`, `<show>`, lists and list functions, state of components, handlers that write, watches for work outside the UI, threads, and how to see who reads what |
| [components.md](components.md) | reusable markup components: `<component>`, props, `{prop}` bindings, slots, scoped style, `::part`, actions, files and hot reload |
| [widgets.md](widgets.md) | `rf-widgets`: each widget with markup, actions and Rust helpers, the `property-grid` inspector, and docking |
| [charts-and-markdown.md](charts-and-markdown.md) | `rf-charts` (line, area, bar, scatter, pie and sparkline charts, a million points) and `rf-markdown` (a Markdown viewer) |
| [math.md](math.md) | `rf-math`: formulas from MathML or TeX, in a line of text or on their own, laid out with the font's MATH table |
| [observers.md](observers.md) | reacting to layout: resize and intersection observers (`ResizeObserver`, `IntersectionObserver`), `in-view` and `content-width` bound to signals, `on-resize` and `on-intersect`, lazy rows and `loading="lazy"`, the loop rule, what it costs |
| [virtual-lists.md](virtual-lists.md) | lists of any length: `repeat` with `item-size` or `virtual` builds only the rows in view; rows of any height, horizontal lists, grids, sticky headers, chats, loading more, going to a row, the keyboard, screen readers, the `Virtualizer` |
| [scrolling.md](scrolling.md) | scroll containers: gliding wheel, touchpad flings, the rubber band, snapping, `scroll_to` and `scroll_into_view`, keys, reduced motion, scroll bars (drag, page, jump, hover) and their look |
| [app-loop.md](app-loop.md) | the window, input mapping, `needs_render`, the GPU renderers and the CPU one, clipboard, pointer lock, IME, threads |
| [app-lifecycle.md](app-lifecycle.md) | hidden, frozen and closing apps (the web's Page Visibility and Page Lifecycle): lifecycle events, `env.visible`, `env.focused`, `env.online`, hidden windows that draw nothing, saving before a quit, window places and dock layouts that come back on the next start |
| [themes-and-languages.md](themes-and-languages.md) | switching themes and languages at run time |
| [locale-formatting.md](locale-formatting.md) | numbers, money, units, dates and times with time zones, relative time, plural forms and lists as JavaScript's `Intl` writes them, in 34 locales; the system's language and regional format; porting date-fns, dayjs and moment |
| [skinning.md](skinning.md) | skins: a whole look for every widget as one CSS file (macOS-inspired, Windows-11-inspired, Tokyo Night colors, flat), parts, icons, metrics, how to write a skin |
| [app-kit.md](app-kit.md) | `rf-app-kit`: undo and redo, form validation; numbers and dates in the user's language |
| [drawing.md](drawing.md) | `svg`, `image`, `canvas` and CPU 3D views |
| [navigation.md](navigation.md) | `rf-router`: routes in markup (nested, index, redirects, not found, lazy pages), params and the query as data paths, links, back and forward, scroll and focus per entry, deep links, the browser's History API; porting React Router |
| [async.md](async.md) | cancel tokens (`AbortController`), promises, work owned by a node or a route, cancel groups and awaitable requests from C, Python, C++ and Swift; porting `useEffect` fetches; React Query is [rf-query](howto-query.md) |
| [credentials.md](credentials.md) | logins and secrets: the system's store (Keychain, Credential Manager, Secret Service, Android Keystore), the system's password picker and the website setup it needs (Associated Domains, Digital Asset Links), password managers that fill renderfi's fields |
| [networking.md](networking.md) | `rf-net`: fetch and axios, WebSockets, Server-Sent Events and `localStorage` for ported web apps, through the OS network stacks; the UI executor; tests with a mock; the C API |
| [howto-query.md](howto-query.md) | `rf-query`: React Query's cache of server data (query keys, stale and gc times, refetch on focus, reconnect and interval, retries, mutations with optimistic updates and rollback, infinite queries, a persisted cache) with results as signals; the table of every hook and `queryClient` call |
| [assets.md](assets.md) | files: one binary with its markup, CSS, languages and images inside, `<link>`, `<include>`, `@import`, the network, loading remote UI safely (documents with a policy), hot reload |
| [c-and-bindings.md](c-and-bindings.md) | C, C++ and Python, and the rules every binding follows |
| [scripting.md](scripting.md) | script sections in markup (`<script type="...">`), the script host registry, how to write a host for a language, generated script bindings, the AngelScript host, plugins and hot reload |
| [typescript.md](typescript.md) | JavaScript and TypeScript on QuickJS: the binding and `renderfi.d.ts`, sections and files as ES modules, type stripping, hot reload, Promises, fetch and AbortController, editor help; logic in TypeScript, frames native, and what it costs |
| [plugins.md](plugins.md) | plugins: widget types, text and image providers and functions in code of your own, linked in (static) or loaded from a folder (dynamic), hot reload, the function registry, plugins in the language server |
| [rich-text.md](rich-text.md) | `contenteditable`: rich text editing in place, with commands, beforeinput and input, the Selection API, undo, the clipboard and the input method; porting Lexical, Slate and TipTap |
| [code-editor.md](code-editor.md) | `code-editor`: a code editor with syntax colors, folding, many carets, find, a minimap and editor services for language servers |
| [data-store.md](data-store.md) | `rf-store`: a local database with live queries, transactions from any thread, views for lists, grids, trees and charts, and crash-safe saving; the sync pattern (outbox, optimistic writes, rollback, offline) |
| [data-grid.md](data-grid.md) | `data-grid`: a table for a million rows with selection, editing, sorting, copy and paste |
| [native-widgets.md](native-widgets.md) | a widget that measures, paints and handles input in your own code (Rust, C, C++): huge grids, scopes, editors |
| [node-graph.md](node-graph.md) | `rf-nodegraph`: a node editor where the nodes are real UI (widgets inside), with ports, wires styled by CSS, pan and zoom, a minimap, undo; 5,000 nodes stay fast |
| [terminal.md](terminal.md) | `rf-terminal`: a terminal element that runs a program on a pty, or shows the bytes of the app's own transport (SSH, a serial port) with keys out as actions; colors by CSS variables |
| [video.md](video.md) | `rf-video`: the `video` element as a player (`src`, `autoplay`, `loop`, `poster`, `object-fit`; `paused`, `current-time` and `playback-rate` as properties; the events as actions); GStreamer on Linux and a built-in format for every platform; no sound yet |
| [custom-widgets-modeler.md](custom-widgets-modeler.md) | building a large widget of your own, shown on the modeler's 3D view: the picture, overlays, input, the gizmo, picking, undo by snapshot, a shared document, pointer lock, tests |
| [cookbook.md](cookbook.md) | 34 complete recipes: forms, validation, undo, editors, lists, trees, dialogs, menus, drag, charts, images, 3D, custom widgets, threads, tests, a single binary |
| [testing.md](testing.md) | `rf-testkit`: drive your app in tests like a user (locators, clicks, keys, waiting, checks, screenshots, goldens) |
| [memory.md](memory.md) | where the memory goes: categories with live byte counts, snapshots and diffs, leak hints, the whole heap and allocations per zone, `RF_MEMORY_LOG`, counting your own memory |
| [inspecting.md](inspecting.md) | look into a running app: the inspector (pick, styles, live edits), the inspection protocol, and `rf-inspect` for scripts and AI agents; an app on a phone from the desktop (USB or Wi-Fi, a pairing code), with the profiler |
| [editing-layouts.md](editing-layouts.md) | the layout editor: select, move, resize and insert elements in the running app, with write-back into the `.rfml` and `.css` files, a diff, undo, and save as component |
| [slim-builds.md](slim-builds.md) | a smaller program: the Cargo features of each crate, presets for a slim app and a game, a size table, the game HUD example |
| [environment.md](environment.md) | every `RF_*` environment variable: its values, its default and the API it mirrors |
| [troubleshooting.md](troubleshooting.md) | warnings and errors, and what causes them |

More in the repository: `docs/DESIGN.md` (decisions), `spec/renderfi.rfspec` and `docs/api.json` (the API as data), `examples/modeler` and `apps/modeler` (a real app: markup, CSS, themes, languages, a full loop), `apps/vterm`, `crates/rf-term` and `crates/rf-terminal` (a terminal emulator; the widget is in [terminal.md](terminal.md)), `site/` (the website, www.renderfi.com).

## Rules that save time

1. **Print the warnings.** `ui.take_warnings()` finds bad CSS, missing images and missing keyframes. Call it every frame while you build.
2. **Update before input.** `ui.update(w, h)` makes the layout that input hits. Set images and register SVGs before the first update.
3. **One root.** Markup has exactly one root element. Wrap in a `<box>`.
4. **Use `widgets.input`** when you use widgets, and route actions to `dock.handle` first.
5. **CSS is modern CSS without the legacy parts.** No `float`, no table layout. Read [what is not supported](css.md#what-is-not-supported).
6. **`var()` only in stylesheets**, not in `style="..."`.
7. **Row keys are path-safe**: letters, digits, `_`, `-`.
8. **Keep the truth in the app.** The UI shows state; actions tell the app what the user did. Setting a property from code never sends an action.
9. **Create popups when they open**, destroy them when they close.
10. **Check without pixels**: `ui.dump_tree()` and `ui.dump_accessibility()`.

## The examples are the tests

Every code block in this guide starts with `// from: path#name` (`# from:` in Python). It is copied from that region of a real file, and `crates/renderfi/tests/guide.rs` checks that the two are equal.
The same test loads every `html` block as markup and every `css` block as CSS, and fails on any warning. Blocks marked `bad` must fail, and the `text` block after them holds the exact message. An `html` block that starts with `<!-- from: path#name -->` and a `css` block that starts with `/* from: path#name */` quote a file of the templates the same way; the template's own tests check that file (`scripts/check_templates.sh`).

```sh
cargo test --release -p renderfi --test guide       # check the guide
RF_GUIDE_SYNC=1 cargo test --release -p renderfi --test guide   # after you change an example: copy it into the guide
scripts/check_guide.sh                              # build and run the C, C++ and Python code
```

On Windows: `scripts\check_guide.cmd` (cmd.exe) or `scripts\check_guide.ps1` (PowerShell).

## The scripts on Windows

Each script in `scripts/` that applies on Windows has two twins with the same name, the same arguments and the same results: a `.ps1` file for PowerShell and a `.cmd` file for cmd.exe. Where this guide shows `scripts/build_c_example.sh`, run `scripts\build_c_example.cmd` or `scripts\build_c_example.ps1`. The twins find Visual Studio's compiler by themselves (`clang-cl`, else `cl`), also outside a developer prompt.

When PowerShell does not allow scripts, use the `.cmd` file, or run the `.ps1` file for this one time with `powershell -ExecutionPolicy Bypass -File scripts\build_c_example.ps1`. That changes no setting.

[scripts/README.md](../../scripts/README.md) lists every script with its twins, the scripts that are not for Windows, and what is different there.

## Coming soon

These are **not** in this guide because they do not exist yet (`docs/ROADMAP.md` has the full list):

- iOS and Android platform layers.
- Sound and controls for video ([video.md](video.md) plays pictures), and PDF viewing.
- Images and other nodes inside rich text (embeds); the editing itself is in [rich-text.md](rich-text.md).
- Tray icons, printing, spell checking.
- More script languages (AngelScript is in [scripting.md](scripting.md), JavaScript and TypeScript in [typescript.md](typescript.md)).
- Animation control from code and events when an animation ends.
- The hard, rare CSS: masonry, Indic shaping, upright Chinese, Japanese and Korean in vertical text, SVG filters on nodes ([what is not supported](css.md#what-is-not-supported)).
