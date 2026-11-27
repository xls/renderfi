# renderfi

A fast, retained, reflected UI engine in Rust with a stable Vulkan-style C ABI.
GPU-first; the CPU backend (fatmap) is the deterministic reference renderer.
Design and decisions: [docs/DESIGN.md](docs/DESIGN.md).
Developer guide (markup, CSS, widgets, app loop, cookbook): [docs/guide/README.md](docs/guide/README.md).
Widgets in native code (node graphs, huge grids, scopes; Rust, C and C++): [docs/guide/native-widgets.md](docs/guide/native-widgets.md).
Security (what untrusted markup and files can do, the sandbox for remote UI): [docs/security.md](docs/security.md).

**Status: milestone 3 in progress.** Markup, CSS (themes through `var()`,
transitions, flex, block flow, grid), languages, SVG icons, input, text
fields, splitters and data bindings work. Linux has a native window (Wayland,
X11) rendered with **Vulkan**; fatmap (CPU) is the reference renderer and
fallback. D3D12 and Metal plug into the same shared GPU code next.

![modeler mock](docs/modeler-m1.png)

## Demos

```sh
cargo run --release -p modeler                          # the modeler in a window (Linux, Vulkan)
RF_RENDERER=cpu cargo run --release -p modeler          # same, CPU reference renderer
cargo run --release -p renderfi --example modeler_markup # PNGs: dark/English, light/German
cargo run --release -p renderfi --example viewport3d    # a CPU 3D view inside a UI -> out/viewport3d.png
cargo run --release -p rf-timeline --example timeline   # the timeline editor: PNGs of both modes, timings
cargo run --release -p rf-charts --example charts       # every chart kind, dark and light, and 1M points zoomed
cargo run --release -p rf-markdown --example markdown   # the guide's README as Markdown, and a 5,000-line edit timing
cargo run --release -p rf-platform --example window     # raw window + input test
cargo run --release -p showcase                         # every CSS animation, transition and effect, with its CSS to edit live
scripts/build_web.sh showcase && python3 scripts/serve_web.py out/web/showcase  # the same in a browser (WebGPU): docs/platforms/web.md
cargo run --release -p vterm                            # a terminal emulator running your shell
cargo run --release -p vterm --example headless         # PNGs of canned terminal output -> out/vterm.png
cargo run --release -p vterm --example bench            # frame cost of 200x60 full-screen updates
```

In vterm: drag to select (double click: a word, triple click: a line,
Alt+drag: a rectangle, Shift+click: extend), **Ctrl+Shift+C** /
**Ctrl+Shift+V** copy and paste, **Ctrl+click** opens a link, the wheel and
**Shift+PageUp/PageDown** scroll the history. `vterm --install-terminfo`
installs its terminfo entry (`TERM=rf-term`). The theme (palette included)
is `apps/vterm/theme.css`; more in the [guide](docs/guide/app-loop.md#terminal-features).

In the modeler:
- Hover and click buttons, tools, outliner rows and keyframes.
- Drag a panel's tab (Viewport, Outliner, Properties, Timeline) onto another
  area to dock it left, right, above, below, or as a tab.
- Drag the bars between areas to resize them.
- **Ctrl+Space** maximizes the hovered area; **R** resets the layout.
- Type in the outliner search box to filter its rows.
- The Timeline panel is a timeline editor in the style of After Effects
  and Final Cut Pro (`crates/rf-timeline`):
  - drag in the ruler to scrub; **Play** runs the animation; the Frame
    field and the playhead show the same frame;
  - click keyframes (Shift or Ctrl adds), drag a box around them, drag
    them in time (they snap to frames, the playhead and markers);
  - right-click a key to set its interpolation (**F9**: easy ease),
    **Delete** removes keys;
  - **Ctrl+wheel** zooms at the pointer, the wheel pans; drag the ends of
    the bar above the ruler, the zoom slider or the scrollbar;
  - **Graph Editor** shows the value curves: drag keys and bezier handles;
  - open a layer with its arrow; drag the blue values; use the Mode and
    Parent lists and the eye, audio, solo and lock switches.
- Scroll the panels with the wheel.
- **T** switches the theme, **L** the language, **Esc** quits.

The modeler's UI is `examples/modeler/` (markup, CSS, themes, language
tables, icons); the app logic is `apps/modeler/src/main.rs`.

## Try it

```sh
sh scripts/bootstrap.sh    # once: clones fatmap (Windows cmd: scripts\bootstrap.cmd; PowerShell: scripts\bootstrap.ps1)
cargo test --workspace
cargo run --release -p renderfi --example modeler     # -> out/modeler.png
scripts/build_c_example.sh                            # C API demo -> out/hello_c.png
cargo build --release -p rf-capi && python3 examples/python/hello.py   # Python (generated ctypes binding)
scripts/build_cpp_example.sh                          # C++ (generated header-only wrapper)
cargo run -p rf-gen                                   # regenerate from spec/renderfi.rfspec
```

## Rust

```rust
let mut ui = renderfi::Ui::new();
let root = ui.add(None, "box", "flex-direction: column; padding: 16; gap: 8; background-color: #1d1f23")?;
ui.add_text(root, "Hello renderfi", "font-size: 24; font-weight: bold")?;
ui.set_root(root)?;
ui.render_to_png("hello.png".as_ref(), 640, 360, 2.0)?;
println!("{}", ui.dump_tree());   // layout as text, for tests and AI agents
```

Other threads use `ui.remote().transaction()`. Changes are applied together
at the next frame boundary.

## C

`include/renderfi/renderfi.h` is generated from the spec. See [examples/c/hello.c](examples/c/hello.c).

```c
RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_API_VERSION_0_1, 0, 1 };
RfContext ctx;
rfCreateContext(&ci, &ctx);
RfNodeCreateInfo ni = { RF_STRUCTURE_TYPE_NODE_CREATE_INFO };
ni.typeName = "box"; ni.typeNameLength = 3;
ni.style = "padding: 8px 16px; color: red"; ni.styleLength = strlen(ni.style);
RfNode box;
rfCreateNode(ctx, &ni, &box); /* type, parent, id, classes, CSS, text and properties in one call */
```

## Layout

| path | what |
|---|---|
| `spec/renderfi.rfspec` | the API and built-in types: the single source of truth |
| `crates/rf-gen` | spec → C header, Rust FFI, reflection tables, `docs/api.json` |
| `crates/rf-core` | node tree, generational handles, reflection, threading, style resolution |
| `crates/rf-layout` | flexbox, block flow, grid; `calc()` lengths |
| `crates/rf-text` | OpenType parsing, kerning, rich-text layout, hit testing |
| `crates/rf-render` | display list, fatmap backend, shared GPU batching and atlases (`gpu/`), CPU 3D views (`soft3d`) |
| `crates/rf-vulkan` | Vulkan backend (Linux, Android; loaded at run time) |
| `crates/rf-d3d12` | Direct3D 12 backend (Windows; written, not yet run: see `docs/platforms/windows.md`) |
| `crates/rf-platform` | windows and input: Wayland, X11, macOS (AppKit), the web (a canvas), headless |
| `crates/rf-webgpu` | WebGPU backend (the web: WebAssembly in a browser, see `docs/platforms/web.md`) |
| `web/` | the loader of a web app (`renderfi.js`), its page and the tests without a browser |
| `crates/rf-objc` | the Objective-C runtime by hand (macOS code only) |
| `crates/rf-markup`, `crates/rf-svg` | markup + CSS cascade, SVG subset |
| `crates/rf-widgets` | reusable widgets on the public API: docking (tabs, drag-to-dock, splits, save/restore), select, menus, checkbox, toggle, slider, number field, colour picker, time ruler, tooltip |
| `crates/rf-timeline` | a timeline editor on rf-widgets: a data model with keyframe evaluation, layers and keys, a graph editor, audio waveforms, video film strips |
| `crates/rf-charts` | `<chart>`: line, area, bar, stacked bar, scatter, pie, donut and sparkline charts; zoom, tooltips, a million points per series |
| `crates/rf-markdown` | `<markdown>`: a CommonMark subset parser and a viewer that rebuilds only the changed blocks |
| `apps/modeler` | the modeler demo app |
| `apps/showcase` | the showcase: every CSS animation, transition and effect, live, with its CSS and markup in editors ([guide](docs/guide/showcase.md)) |
| `crates/rf-term` | terminal emulation: VT parser, screen model, key encoding, Linux pty |
| `crates/rf-app` | glue for apps in a native window: Vulkan with CPU fallback, input mapping |
| `apps/vterm` | a terminal emulator on renderfi (one text node per row, spans per color run) |
| `crates/fatmap-sys` | builds vendored fatmap with the system C compiler |
| `crates/renderfi` | Rust API: frame loop, CSS-style declarations, headless rendering |
| `crates/rf-capi` | C ABI (`librenderfi_c`), signatures checked against the spec at compile time |
| `third_party/fatmap` | fatmap (the CPU renderer), cloned by `scripts/bootstrap.sh` at the commit in `third_party/fatmap.lock` |

There are no third-party Rust crates in the dependency graph.

## App pixels and 3D views

`<image src="name" fit="contain"/>` shows pixels the app sets with
`Ui::set_image(name, w, h, pixels)` (C: `rfSetImage`). Updating an image of
the same size only repaints: a 3D view can send a new frame every frame.
`rf_render::soft3d::Soft3d` renders lit meshes on the CPU (fatmap's fm3d) for
such a view; GPU 3D views will use the same node.

## Image files

`Ui::load_image(name, bytes)` and `Ui::load_image_file(name, path)` decode
an image file and show it in `<image src="name"/>` (C: `rfLoadImage`).
`load_image_async` / `load_image_file_async` decode on worker threads; the
image appears at the next `update`. Errors are returned and also reported by
`take_warnings`.

The decoders are in `rf-image` (no dependencies): PNG, JPEG (baseline,
progressive, lossless), BMP, ICO, TGA, QOI, PSD, HDR and DDS. Each format is
a `DecoderProvider`; apps add their own with
`ui.decoders_mut().add_decoder_first(...)`. A 4000 x 3000 JPEG decodes in
about 55 ms (progressive: about 170 ms).

    cargo run --release -p renderfi --example photo -- path/to/file.jpg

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

\* with only the Radeon Vulkan driver: the installed NVIDIA driver costs
every Vulkan app on this machine about 150 ms at start.

Typing in a 100,000-line editor: 0.21 ms per key (egui 41 ms, Qt Quick
47 ms, Electron 99 ms, Slint 1.9 s). Live charts are slower than egui
and Electron (0.92 ms per frame against 0.17 and 0.30 ms).

## License

MIT. Bundled Noto fonts: SIL OFL 1.1 (`assets/fonts/OFL.txt`).

## Roadmap

See [docs/ROADMAP.md](docs/ROADMAP.md) for the backlog and [docs/scripting.md](docs/scripting.md) for the scripting plan.
