# renderfi

renderfi is a UI library in Rust that draws on the GPU. You write the UI
as markup (RFML, a markup like HTML) and CSS. Your app logic stays in your
own language: input goes in, and named actions come out. The UI never
calls your code.

renderfi draws with Vulkan, Direct3D 12, Metal or WebGPU, or on the CPU.
It runs on Linux, Windows, macOS and the web. The C API is generated from
one spec file, with bindings for C, C++, Python, Swift, AngelScript and
JavaScript/TypeScript (through QuickJS).

The main purpose: an AI agent takes a web app (HTML and CSS, or React) and
ports it to a native renderfi app. So renderfi follows modern CSS, and its
docs are tested, so that an agent can trust them.

![The showcase app: the state and signals demo, with its CSS in a live editor](docs/images/showcase.webp)

renderfi is not released. The APIs change freely before 1.0.

## Contents

[Pictures](#pictures) ·
[What it has](#what-it-has) ·
[Performance](#performance) ·
[Quick start](#quick-start) ·
[What is missing](#what-is-missing) ·
[Documentation](#documentation)

## Pictures

All pictures come from the apps and examples of this repository. They were
drawn headless on the GPU (Vulkan) at scale 2.

| | |
|---|---|
| ![The modeler with the DamagedHelmet glTF sample in Material shading and the Materials tab](docs/images/modeler.webp) | ![The node graph app: nodes with sliders and a select inside, wires, a minimap](docs/images/nodegraph.webp) |
| The modeler (`apps/modeler`): the Khronos DamagedHelmet sample in four 3D views in Material shading, and its five texture maps in the Materials tab. | The node graph (`apps/nodegraph`): the nodes are real UI with widgets inside; CSS styles the wires. |
| ![The CSS editor of the showcase with a completion list and the doc of the selected property](docs/images/code-completion.webp) | ![The rich text editor demo: a toolbar and an editable document with a heading, a list and a quote](docs/images/rich-text.webp) |
| The code editor with a completion list. The list and the docs come from the live type registry (`rf-complete`). | Rich text editing (`contenteditable`) with a toolbar, in the platform skin, light side. |
| ![A dashboard with four tiles, sparklines, a live line chart with a tooltip, an area, a donut and a bar chart](docs/images/dashboard.webp) | |
| A live dashboard with `rf-charts`: one new sample per frame (`crates/rf-charts/examples/dashboard.rs`). | |

## What it has

The UI:

- Markup and CSS: the cascade, `@layer`, `@container`, `@supports`,
  `:has()`, `:is()`, `:where()`, Flexbox, Grid, `position: sticky`,
  transitions, keyframes, filters, `backdrop-filter`, masks, 3D transforms.
  An HTML preset knows `div`, `p`, `h1`, `a`, `ul` and the other common
  elements. Tables map to Grid; there are no floats and no quirks mode.
- Components with props, slots and scoped style
  ([components.md](docs/guide/components.md)).
- Widgets in the CSS: forms, menus, dialogs, tabs, docking, tree view,
  data grid, property grid, code editor, node graph, charts, Markdown, math,
  color and date pickers ([widgets.md](docs/guide/widgets.md)).
- Skins: Harbor (like macOS), Slate (like Windows 11) and Mono, each with a
  dark and a light side, and a platform skin that picks the skin of the
  running system ([skinning.md](docs/guide/skinning.md)).
- Text: shaping, right-to-left text, color emoji, font fallback, hinted
  and LCD text.
- Rich text editing with `contenteditable`
  ([rich-text.md](docs/guide/rich-text.md)).

The app:

- Reactive state in signals: expressions in the markup, computed signals,
  two-way `bind`, lists. A write changes only the readers of that signal
  ([state.md](docs/guide/state.md)).
- Routes and history with `rf-router` ([navigation.md](docs/guide/navigation.md)).
- Async work with cancel tokens, promises and scopes, like
  `AbortController` ([async.md](docs/guide/async.md)).
- Fetch, WebSockets, Server-Sent Events and a `localStorage` in `rf-net`
  ([networking.md](docs/guide/networking.md)); a local store with live
  queries in `rf-store` ([data-store.md](docs/guide/data-store.md)).
- View transitions ([css.md](docs/guide/css.md#view-transitions)),
  ResizeObserver and IntersectionObserver
  ([observers.md](docs/guide/observers.md)), virtual lists
  ([virtual-lists.md](docs/guide/virtual-lists.md)), Intl formatting of
  numbers, dates and plurals ([locale-formatting.md](docs/guide/locale-formatting.md)).
- Plugins in C, C++ or Rust, linked in or loaded from a folder with hot
  reload ([plugins.md](docs/guide/plugins.md)).
- Script hosts outside the core: AngelScript and JavaScript/TypeScript on
  QuickJS ([scripting.md](docs/guide/scripting.md),
  [typescript.md](docs/guide/typescript.md)). Handlers in TypeScript are
  fine: a handler that writes 1,000 signals takes 0.2 ms. Heavy computation
  belongs in Rust: a loop of pure arithmetic in QuickJS is about 10 times
  slower than in Rust.
- Tools: an inspector (styles, box model, accessibility, a console), a
  profiler with a GPU lane, and a protocol that lets a script or an AI
  agent read and drive a running app as text
  ([inspecting.md](docs/guide/inspecting.md)).
- Tests without a window: `Ui::render_to_image`, `Ui::dump_tree` and
  `rf-testkit` ([testing.md](docs/guide/testing.md)).
- An accessibility tree, with a screen reader bridge on Linux (AT-SPI).

## Performance

`bench/` compares renderfi with egui, Electron, Qt Quick and Slint in seven
scenarios, measured from outside the process ([bench/README.md](bench/README.md)).
The machine: an AMD Ryzen AI Max+ 395 laptop, Linux, Wayland, vsync off.
The run of 2026-11-27 ([full tables](bench/results/2026-11-27-ryzen-ai-max-395.md)):

| | renderfi | egui | Electron |
|---|---|---|---|
| hello window: resident memory | 43 MB | 111 MB | 717 MB |
| hello window: file to ship | 7.2 MB | 11 MB | 287 MB |
| hello window: start to first frame (warm) | 190 ms | 243 ms | 240 ms |
| type a key in a 100,000-line editor | 0.21 ms | 41 ms | 99 ms |
| move 500 cards with shadows, per frame | 0.70 ms | 1.5 ms | 3.7 ms |

On that machine the installed NVIDIA Vulkan driver adds about 150 ms to
the start of every Vulkan app. With only the Radeon driver, renderfi shows
its first frame in 33 ms and egui in 63 ms.

On 2026-11-27 renderfi lost one scenario: 4 live charts took 0.92 ms per
frame (egui 0.17 ms, Electron 0.30 ms). Since 2026-11-30 the GPU draws
lines as pieces, and the frame takes 0.10 ms (egui 0.17 ms, same machine;
[perf-log.md](docs/perf-log.md#live-charts-line-pieces-on-the-gpu-2026-11-30)).
The results file lists the known limits of these numbers.

## Quick start

renderfi is not on crates.io. Clone the repository, then get the CPU
renderer (fatmap) once:

```sh
sh scripts/bootstrap.sh                  # Windows: scripts\bootstrap.cmd
cargo run --release -p showcase          # every demo, with its CSS to edit live
cargo run --release -p modeler           # a 3D modeler with docking panels
cargo run --release -p nodegraph         # the node graph
cargo run --release -p code              # a code editor that opens a folder
```

A first app in Rust. The UI is markup and CSS; the app loads it and
writes a picture without a window. This code is from
[`crates/renderfi/examples/guide_hello.rs`](crates/renderfi/examples/guide_hello.rs):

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

```sh
cargo run --release -p renderfi --example guide_hello            # writes out/guide/hello.png
cargo run --release -p renderfi --example guide_hello -- window  # the same in a window
```

The same idea in Python, through the binding that is generated from the
spec. This code is from [`examples/python/hello.py`](examples/python/hello.py):

```python
# from: examples/python/hello.py#readme
lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root, "target", "release", lib_name))

# a Context owns the context; its parts are objects (ui.styles, ui.data, ui.engine.plugins)
ui = rf.Context(lib)

markup = """
<box style="flex-direction: column; padding: 24; gap: 10; background-color: #1d1f23; color: #d8dbe0">
  <style> .title { font-size: 26 } .py { color: #ffd43b } </style>
  <text class="title">Hello from <b class="py">Python</b></text>
  <text>Every type and function here was generated from spec/renderfi.rfspec.</text>
  <repeat each={langs} style="flex-direction: row; gap: 8">
    <text text={item.name} style="padding: 4 10; border-radius: 4; background-color: #2f3238"/>
  </repeat>
</box>
"""
ui.set_root(ui.load_markup(markup))  # a markup error raises rf.RenderFiError

# a list signal: rows with a key and fields (the markup shows them in a repeat)
names = ["C", "Rust", "Python", "Swift", "C#"]
ui.data.set_list("langs", [(str(i), {"name": name}) for i, name in enumerate(names)])

out = os.path.join(root, "out", "hello_python.png")
os.makedirs(os.path.join(root, "out"), exist_ok=True)
ui.render_to_image(rf.RfRenderToImageInfo(path=out, width=640, height=200))  # PNG: from the extension
print("wrote", out)
```

```sh
cargo build --release -p rf-capi && python3 examples/python/hello.py
```

The C, C++ and Swift versions are in
[c-and-bindings.md](docs/guide/c-and-bindings.md). To use renderfi in your
own app, add path dependencies as the
[quick start of the guide](docs/guide/README.md#quick-start) shows. The
web build is in [web.md](docs/platforms/web.md).

## What is missing

- iOS and Android: not started.
- Linux is the main platform. Windows and macOS run the demo apps, but
  newer parts were only type-checked there. The screen reader bridges for
  Windows and macOS have not run with Narrator, NVDA or VoiceOver.
- The web build draws with a real WebGPU in tests, but it was not opened
  in a browser yet.
- CSS and the web platform: the parity matrix counts what is done
  ([parity.md](docs/parity.md)):

  | part | done | partial | missing |
  |---|---|---|---|
  | CSS | 55 | 17 | 27 |
  | DOM and platform APIs | 33 | 21 | 5 |
  | library patterns (React and the like) | 25 | 6 | 1 |

  Missing are, for example: anchor positioning, `writing-mode`,
  `border-image`, counters, `oklch()`, scroll and animation events, touch
  events with many fingers, and video.

The full list is in [ROADMAP.md](docs/ROADMAP.md).

## Documentation

| document | what is in it |
|---|---|
| [the guide](docs/guide/README.md) | markup, CSS, widgets, state, the app loop, a cookbook; every example in it is tested |
| [porting from the web](docs/guide/porting-from-the-web.md) | what carries over from HTML, CSS and React, and what is different |
| [parity.md](docs/parity.md) | each web feature and its status, with a test as proof |
| [c-and-bindings.md](docs/guide/c-and-bindings.md) | the C API, C++, Python, Swift |
| platforms | [Linux](docs/platforms/linux.md), [Windows](docs/platforms/windows.md), [macOS](docs/platforms/macos.md), [the web](docs/platforms/web.md) |
| [slim-builds.md](docs/guide/slim-builds.md) | Cargo features and binary sizes |
| [DESIGN.md](docs/DESIGN.md) | the architecture and the decisions |
| [perf-log.md](docs/perf-log.md) | measured performance work |

For AI agents, the skills in [.claude/skills](.claude/skills) give the
procedures: [port-web-app](.claude/skills/port-web-app/SKILL.md) to port a
web or React app, [build-renderfi-app](.claude/skills/build-renderfi-app/SKILL.md)
to start an app, [test-and-debug](.claude/skills/test-and-debug/SKILL.md)
for headless tests and the profiler, and
[contribute-to-renderfi](.claude/skills/contribute-to-renderfi/SKILL.md)
for the rules of this repository. [CLAUDE.md](CLAUDE.md) lists all of them.

## License

MIT. The bundled Noto fonts are under the SIL Open Font License 1.1
(`assets/fonts/OFL.txt`).
