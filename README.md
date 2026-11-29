# renderfi

**Native desktop apps from HTML and CSS, drawn on the GPU, without a browser.**

renderfi is a UI library in Rust. You write the UI in markup and real,
modern CSS. renderfi draws it with Vulkan, Direct3D 12, Metal or WebGPU.
Your app logic stays in Rust, C, C++, Python, Swift or AngelScript. The
result is one small native program instead of an Electron app with a
browser inside.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](#license)
[![Rust edition 2024](https://img.shields.io/badge/Rust-edition%202024-orange.svg)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS%20%7C%20Web-informational.svg)](#platforms)
[![GPU](https://img.shields.io/badge/GPU-Vulkan%20%7C%20D3D12%20%7C%20Metal%20%7C%20WebGPU-informational.svg)](#rendering-backends)
[![Bindings](https://img.shields.io/badge/bindings-C%20%7C%20C%2B%2B%20%7C%20Rust%20%7C%20Python%20%7C%20Swift%20%7C%20AngelScript-informational.svg)](#language-bindings)
[![Status: pre-1.0](https://img.shields.io/badge/status-pre--1.0-yellow.svg)](#status)

![The showcase app: a glass demo with backdrop-filter, and its CSS in a live editor](docs/images/showcase.webp)

## Why renderfi

- **Bring your web app over.** Markup that looks like HTML, and CSS with
  the cascade, Grid, Flexbox, container queries, `:has()`, `@layer`,
  animations and effects. An HTML preset knows `div`, `p`, `ul` and
  friends. See [porting from the web](docs/guide/porting-from-the-web.md).
- **Small and fast.** A hello window ships as one 7.2 MB file and uses
  43 MB of memory, against 287 MB and 717 MB for Electron
  ([benchmarks](#benchmarks)). An idle app does no work.
- **Made for AI agents too.** The guide is written for AI models and every
  code block in it is tested. A running app can be read and driven as text
  over a protocol, so an agent can port a page, look at the result and fix
  the CSS itself.
- **One API for every language.** A C API in the style of Vulkan is
  generated from one spec file, with bindings for C, C++, Rust, Python,
  Swift and AngelScript.
- **No third-party crates.** Nothing from crates.io, no browser engine, no
  Skia. The OS and GPU libraries are opened directly.

## Contents

[Features](#features) ·
[A first app](#a-first-app) ·
[Getting started](#getting-started) ·
[Benchmarks](#benchmarks) ·
[Status](#status) ·
[Documentation](#documentation)

## Features

### Rendering backends

| Backend | Where | Notes |
|---|---|---|
| Vulkan | Linux (and Android later) | the main GPU backend, loaded at run time |
| Direct3D 12 | Windows | same shared GPU code as Vulkan |
| Metal | macOS | same shared GPU code as Vulkan |
| WebGPU | the browser, as WebAssembly | WGSL shaders, a canvas as the window |
| CPU (fatmap) | everywhere except the web | the reference renderer: exact pictures for tests, and a fallback (`RF_RENDERER=cpu`) |

All backends draw the same display list: text, vector shapes, images,
shadows, effect layers and 3D transforms. 3D scenes in the UI work on
every backend except WebGPU (not yet).

### Platforms

| Platform | Window system | State |
|---|---|---|
| Linux | Wayland, X11, headless | done; the main development platform |
| Windows | Win32 | done; runs the modeler, multiwindow and the terminal |
| macOS | AppKit (by hand through the Objective-C runtime, public APIs only) | done; runs the modeler, multiwindow and the Swift demo |
| Web | a `<canvas>` with WebGPU | built and drawn with a real WebGPU in tests; not yet tried in a browser ([web.md](docs/platforms/web.md)) |
| iOS, Android | | later |

Per platform: clipboard formats, drag and drop, multiple and popup windows,
system dark/light, accent colour and reduced motion, file dialogs,
notifications, transparent windows with OS materials, and a frame clock
from the display.

### Language bindings

The API is described once, in [`spec/renderfi.rfspec`](spec/renderfi.rfspec).
The generator `rf-gen` writes every binding from it, so no binding can drift
from the library.

| Language | What you get |
|---|---|
| Rust | the full engine as crates (`renderfi`, `rf-widgets`, `rf-app`, ...) |
| C | `include/renderfi/renderfi.h` and `librenderfi_c` (`sType`/`pNext` structs, handles, result codes, versions) |
| C++ | `include/renderfi/renderfi.hpp`, a C++17 header-only wrapper |
| Python | `bindings/python/renderfi.py`, a `ctypes` module |
| Swift | a Swift package with a generated wrapper (`examples/swift`) |
| Tools and AI | `docs/api.json`: the whole API as data (also served at run time by `rfGetSchemaJson`) |
| AngelScript | `bindings/angelscript`, and an example host with plugins and hot reload (`examples/angelscript`, Linux; [guide](docs/guide/scripting.md)) |

From C you can build a whole app: windows, the run loop, widgets, the
clipboard, file dialogs and the profiler. Widgets can also be written in
native code (Rust, C, C++, Python) with their own layout, drawing, input
and accessibility.

### CSS and markup

| Area | What works |
|---|---|
| Markup | RFML (an HTML-like markup), an HTML preset, data bindings (`text={user.name}`, `<repeat>`), named actions, components with props, slots and scoped style |
| Cascade | specificity, `@layer`, `@supports`, `@container`, `@property` (typed and animatable), `inherit`/`initial`/`unset`/`revert`, custom properties for themes |
| Selectors | `:has()`, `:is()`, `:where()`, `:not()`, `:nth-*`, `+`, `~`, attribute selectors, `:focus-within`, `:focus-visible`, `::before`, `::after`, `::part()` |
| Layout | Flexbox, Grid, block flow, multi-column, `position: sticky` and `fixed`, `z-index`, `aspect-ratio`, `calc()`, `min()`, `max()`, `clamp()`, `em`, `rem`, `vw`, `vh` and the other units |
| Motion | transitions, keyframe animations, morphing between shapes, kinetic scrolling and scroll snapping, reduced motion |
| Effects | `filter`, `backdrop-filter` (glass), blend modes, masks, `clip-path`, group opacity, 3D transforms with `perspective` |
| Boxes | gradients, several and inset shadows, a border and radius per side, `outline`, `text-shadow`, `color-mix()` |
| Text | shaping, kerning, bidirectional and right-to-left text, colour emoji, crisp hinted and LCD text, font fallback, MathML and a TeX subset |
| Graphics | SVG (with clip paths, masks, filters, patterns and markers), images, canvas drawings, 3D views in the UI |

renderfi follows modern HTML and CSS. Old layout (tables and floats) maps
to Grid and Flexbox; there is no quirks mode.

### Widgets

Every widget is styled with CSS only and comes in three built-in skins
(Harbor, Mono, Slate), each with a dark and a light side.

| Group | Widgets |
|---|---|
| Forms | button, text field, text area, search and password fields, select, combo box, checkbox, toggle, radio, segmented control, slider, number field |
| Layout | tabs, toolbar, accordion, breadcrumbs, docking (splits, tab groups, drag to dock, save and restore), carousel |
| Data | tree view, data grid (widgets in cells, fast with a million rows), property grid |
| Editors | code editor (syntax highlighting, folding, multiple carets, minimap, language servers), node graph (the nodes are real UI with widgets inside; wires styled by CSS; minimap, undo) |
| Content | charts (line, area, bar, scatter, pie, sparkline), Markdown viewer, math |
| Pickers | colour, date and time pickers |
| Overlays | menus, tooltips, dialogs, toasts, progress, spinner |

The engine also has an accessibility tree (with screen reader bridges on
Linux, Windows, macOS and the web), undo and redo, form validation, translations, and a sandbox for
markup that is not trusted.

<p>
  <img src="docs/images/skins-slate-dark.webp" width="49%" alt="The skins gallery in the Slate skin, dark, with a dialog, a menu and toasts">
  <img src="docs/images/skins-slate-light.webp" width="49%" alt="The skins gallery in the Slate skin, light">
</p>

### Tools for developers and AI agents

| Tool | What it does |
|---|---|
| Inspector | pick an element, see and edit its styles live, box model, flex and grid overlays, accessibility, animations, a console; inside the app or in its own window |
| Layout editor | move, resize and insert elements in the running app; writes the changes back into your `.rfml` and `.css` files (Ctrl+Shift+E) |
| Profiler | frame times per part, with a GPU lane (Ctrl+Shift+P) |
| Inspection protocol | JSON over a local socket; read the UI as text, click, type, wait, change styles, take screenshots |
| `rf-inspect` | the command-line client of the protocol, for scripts, tests and AI agents |
| Test kit | `rf-testkit`: query by role, text or selector, click and type, golden pictures, without a window |
| Headless rendering | `Ui::render_to_image` and `Ui::dump_tree`: a picture and the layout as text, with no window and no GPU |

The tools are off in release builds unless the app turns them on, and a
build without the `tools` feature has none of their code.

### Optional crates

The core stays small. Larger parts live in their own crates, and Cargo
features leave out what an app does not use
([slim builds](docs/guide/slim-builds.md)).

| Crate | What it is |
|---|---|
| `rf-widgets` | the widgets above, in feature groups |
| `rf-charts`, `rf-markdown`, `rf-math`, `rf-nodegraph` | charts, Markdown, math typesetting, a node graph editor |
| `rf-image` | own image decoders (PNG, JPEG, WebP, GIF, TIFF, BMP, ICO, TGA, QOI, PSD, HDR, DDS) and a thumbnail pipeline that decodes at the size on screen |
| `rf-lsp`, `rf-syntax` | a language server client and syntax highlighting for the code editor; a language server for RFML and CSS (`rfml-language-server`) |
| `rf-complete` | code completion, hover docs, color values and image previews for RFML and CSS, read from the live type registry |
| `rf-plugin` | write plugins in Rust: the C ABI as Rust types and the table of functions a plugin calls (see [docs/guide/plugins.md](docs/guide/plugins.md)) |
| `rf-term` | terminal emulation (used by the `vterm` app) |
| `rf-services` | file dialogs, notifications, single instance, URL schemes |
| `rf-bundle` | asset bundles, also signed (Ed25519) for remote UI |
| `rf-audio` | **early**: sound devices (PipeWire, ALSA, WASAPI, CoreAudio) and a real-time mixer; see [docs/audio.md](docs/audio.md) |

| Build | Binary |
|---|---|
| hello (core only, one font, GPU renderer only) | 3.9 MB |
| slim (core and basic widgets, one font, GPU renderer only) | 4.2 MB |
| full (the modeler: every widget, the tools, the CPU renderer) | 13.0 MB |

Linux x86-64; the small builds with the `slim` profile, the full one with
`dist` ([slim-builds.md](docs/guide/slim-builds.md)).

![The effects gallery: glass, blend modes, masks, a 3D card flip, cover flow and a morph](docs/images/effects.webp)

## A first app

The UI is markup and CSS. The app loads it, feeds input in, and gets named
actions back. The UI never calls your code. This is the quick start of the
guide, from
[`crates/renderfi/examples/guide_hello.rs`](crates/renderfi/examples/guide_hello.rs):

```rust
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
cargo run --release -p renderfi --example guide_hello            # -> out/guide/hello.png
cargo run --release -p renderfi --example guide_hello -- window  # the same in a window
```

The same from C, from [`examples/c/guide.c`](examples/c/guide.c) (built
and run by `scripts/check_guide.sh`):

```c
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text text={title}>Title</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

/* Load markup, style it, fill its data, and add a button made in code. */
static int setup(RfContext ctx, RfNode* root, RfNode* button) {
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), root)); /* RF_ERROR_PARSE: read the text with rfGetLastError */
    CHECK(rfSetRoot(ctx, *root));

    const char* css = ".btn:hover { background-color: #454953 }";
    CHECK(rfSetStylesheet(ctx, "theme", 5, css, strlen(css))); /* same name again: replace it */

    RfValue title = string_value("Hello from C");
    CHECK(rfSetData(ctx, "title", 5, &title));
    /* ... */
}

/* Make a node in one call. */
RfNodeCreateInfo ni = { RF_STRUCTURE_TYPE_NODE_CREATE_INFO };
ni.typeName = "box"; ni.typeNameLength = 3;
ni.style = "padding: 8px 16px; color: red"; ni.styleLength = strlen(ni.style);
RfNode box;
rfCreateNode(ctx, &ni, &box); /* type, parent, id, classes, CSS, text and properties in one call */
```

Actions come back from a queue: `while (rfNextAction(ctx, &a) == RF_SUCCESS) { ... }`.
The [guide](docs/guide/c-and-bindings.md) has the full program, and the
same in C++ and Python.

## Getting started

renderfi is not on crates.io yet. Clone the repository, then fetch the CPU
renderer (fatmap) once:

```sh
sh scripts/bootstrap.sh       # Windows: scripts\bootstrap.cmd or scripts\bootstrap.ps1
cargo test --workspace
```

Run the demo apps (each opens a window; `RF_RENDERER=cpu` forces the CPU
renderer):

```sh
cargo run --release -p showcase    # every CSS animation and effect, every widget and skinning, with the CSS to edit live
cargo run --release -p effects     # the effects gallery: glass, blend modes, masks, 3D, morphing
cargo run --release -p skins       # every widget in every skin
cargo run --release -p modeler     # a 3D modeler: docking, outliner, properties, timeline, 3D views
cargo run --release -p code        # a code editor that opens a folder, with language servers
cargo run --release -p vterm       # a terminal emulator running your shell
cargo run --release -p nodegraph   # a node graph editor
```

Without a window:

```sh
cargo run --release -p rf-widgets --example skins      # -> out/skins-*.png
cargo run --release -p rf-widgets --example effects    # -> out/effects*.png
cargo test --release -p showcase --test showcase pictures  # -> out/showcase/*.png, out/showcase/widgets/*.png
cargo test --release -p modeler --bin modeler pictures -- --ignored   # -> out/modeler/*.png
```

The pictures in this README were made this way, with the CPU renderer.

In a browser (WebGPU), see [docs/platforms/web.md](docs/platforms/web.md):

```sh
scripts/build_web.sh showcase && python3 scripts/serve_web.py out/web/showcase
```

```bat
rem Windows
scripts\build_web.cmd showcase && python scripts\serve_web.py out\web\showcase
```

Other languages:

```sh
scripts/build_c_example.sh                                             # C -> out/hello_c.png
scripts/build_cpp_example.sh                                           # C++
cargo build --release -p rf-capi && python3 examples/python/hello.py   # Python
scripts/build_angelscript_example.sh                                   # AngelScript host (fetches AngelScript)
cargo run -p rf-gen                                                    # regenerate the bindings from the spec
cargo run -p rf-shadergen                                              # regenerate the HLSL, MSL, WGSL UI shaders from the GLSL
```

On Windows the scripts have the same names with `.cmd` (cmd.exe) and `.ps1`
(PowerShell) in the place of `.sh`:

```bat
scripts\build_c_example.cmd
scripts\build_cpp_example.cmd
cargo build --release -p rf-capi && python examples\python\hello.py
scripts\build_angelscript_example.cmd
```

They find Visual Studio's compiler (`clang-cl`, else `cl`) by themselves.
[scripts/README.md](scripts/README.md) lists every script and its twins.

To use renderfi in your own app, add path dependencies; the
[quick start](docs/guide/README.md#quick-start) lists them.

![The modeler: four 3D views, an outliner, properties and a timeline, in docking panels](docs/images/modeler.webp)

## Benchmarks

`bench/` compares renderfi with Electron, Flutter, Qt Quick, Slint and
egui in seven scenarios, measured from outside the process
([bench/README.md](bench/README.md)). First run, 2026-11-27, on an AMD
Ryzen AI Max+ 395 laptop (Linux, Wayland, vsync off; Flutter not
installed), [full tables](bench/results/2026-11-27-ryzen-ai-max-395.md):

| hello window | renderfi | egui | Slint | Qt Quick | Electron |
|---|---|---|---|---|---|
| resident memory | 43 MB | 111 MB | 135 MB | 201 MB | 717 MB |
| file to ship | 7.2 MB | 11 MB | 20 MB | (system Qt) | 287 MB |
| start to first frame (warm) | 190 ms (33 ms *) | 243 ms (63 ms *) | 116 ms | 118 ms | 240 ms |

\* with only the Radeon Vulkan driver: the NVIDIA driver installed on that
machine costs every Vulkan app about 150 ms at start.

Typing in a 100,000-line editor: 0.21 ms per key (egui 41 ms, Qt Quick
47 ms, Electron 99 ms, Slint 1.9 s). Moving 500 shadowed cards: 0.70 ms
per frame (egui 1.5 ms, Electron 3.7 ms). Where renderfi is slower: live
charts take 0.92 ms per frame (egui 0.17 ms, Electron 0.30 ms). The
results file lists the known limits of these numbers.

## Status

renderfi is **pre-1.0** and not released. The APIs, the C ABI and the
markup still change without notice. It is built in the open, with
detailed notes on what works and what does not:

- Linux is the main platform. Windows and macOS run the demo apps; parts
  that are newer were only type-checked there.
- The web build runs with a real WebGPU in tests but has not been opened
  in a browser yet.
- The screen reader bridges for Windows and macOS are only type-checked;
  they have not run with Narrator, NVDA or VoiceOver yet.
- Planned next: more of the
  text stack (Indic scripts, variable fonts), a rich text editor,
  packaging, iOS and Android, and more script languages after AngelScript.

The full list is in [docs/ROADMAP.md](docs/ROADMAP.md).

## Documentation

| Document | What |
|---|---|
| [Developer guide](docs/guide/README.md) | markup, CSS, widgets, the app loop, a cookbook; every example is tested |
| [Porting from the web](docs/guide/porting-from-the-web.md) | what carries over from HTML and CSS, and what is different |
| [CSS reference](docs/guide/css.md) | every property and selector |
| [C and other languages](docs/guide/c-and-bindings.md) | the C API, C++, Python, Swift and the binding rules |
| [Scripting](docs/guide/scripting.md) | Script sections in markup, script hosts for any language, AngelScript: plugins, hot reload, the generated bindings |
| [Inspecting a running app](docs/guide/inspecting.md) | the inspector, the protocol, and how an AI agent drives an app |
| [Slim builds](docs/guide/slim-builds.md) | Cargo features and sizes |
| [Security](docs/security.md) | the sandbox for markup that is not trusted, signed bundles |
| [Platforms](docs/platforms/) | Linux, Windows, macOS, the web |
| [Design](docs/DESIGN.md) | the architecture and the decisions |
| [Roadmap](docs/ROADMAP.md) | what is done, in progress and planned |

## License

MIT. The bundled Noto fonts are under the SIL Open Font License 1.1
(`assets/fonts/OFL.txt`).
