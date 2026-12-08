# renderfi

renderfi is a GPU UI library in Rust. You write the UI as markup (RFML, like HTML) and CSS. The app logic stays in your own language: input goes in, named actions come out. It has a C API that is generated from one spec, with bindings for C, C++, Python, Swift, AngelScript and JavaScript/TypeScript (QuickJS). It draws with Vulkan, Direct3D 12, Metal, WebGPU or on the CPU, on Linux, Windows, macOS, iOS, Android and the web.

Its main purpose: AI agents port HTML/CSS (React) web apps to native renderfi apps. So parity with modern CSS, and docs that are true, come first.

## Where things are

| what | where |
|---|---|
| the guide (start here) | `docs/guide/README.md` |
| what of the web platform renderfi has | `docs/parity.md` |
| the API as data | `spec/renderfi.rfspec`, `docs/api.json` |
| decisions and state | `docs/DESIGN.md`, `docs/ROADMAP.md` |
| each platform | `docs/platforms/linux.md`, `docs/platforms/windows.md`, `docs/platforms/macos.md`, `docs/platforms/ios.md`, `docs/platforms/android.md`, `docs/platforms/web.md` |
| the crates | `crates/renderfi` (the core API), `crates/rf-widgets`, `crates/rf-app`, `crates/rf-platform`, `crates/rf-capi`, `crates/rf-gen` |
| apps and examples | `apps/showcase`, `apps/modeler`, `examples/port`, `examples/net_demo` |
| templates for users' own repositories | `templates/app` (an app with a component and a CSS-aware native widget), `templates/plugin` (a widget as a plugin); outside the workspace, checked by `scripts/check_templates.sh` |
| how-to guides | `docs/guide/howto-*.md`, listed in [docs/guide/README.md](docs/guide/README.md#how-to-guides) |
| the terminal widget | `crates/rf-terminal` (the `<terminal>` element), `examples/terminal`, `examples/ssh-client` (a Cargo project of its own, outside the workspace: the only sample with crates.io dependencies), [docs/guide/terminal.md](docs/guide/terminal.md) |
| video | `crates/rf-video` (the `<video>` element as a player; GStreamer on Linux, a built-in format everywhere), [docs/guide/video.md](docs/guide/video.md) |
| script hosts | `examples/angelscript`, `examples/quickjs` (JavaScript and TypeScript, [docs/guide/typescript.md](docs/guide/typescript.md)), `examples/scripting/live_editor.h` (the live editor that both hosts share, `--live`) |
| the website (www.renderfi.com) | `site/` (the landing page and the demos page; `site/apps.txt` lists the demos), built by `scripts/build_pages.sh` |
| porting tools | `tools/rf-port` (`capture.mjs`: a DOM from the running web app in headless Chromium; `rf-port rfml`, `diff`, `changes`), [docs/guide/howto-port-by-diff.md](docs/guide/howto-port-by-diff.md) |
| plugins | `crates/rf-plugin` (plugins in Rust), `include/renderfi/renderfi_plugin.h` (plugins in C), `examples/plugins`, [docs/guide/plugins.md](docs/guide/plugins.md) |

## Skills

The skills are in `.claude/skills`. Load the one that fits the task.

| skill | use it to |
|---|---|
| `build-renderfi-app` | start an app in Rust or through a binding: the loop, markup, CSS, components, state and actions, assets, the inspector, the profiler |
| `port-web-app` | port a web or React app: inventory, the HTML preset, components, state, network and storage, compare with the browser, record gaps in `PORTING_GAPS.md` |
| `add-custom-widget` | choose and write a markup component, a node type, a composite widget, a native widget or an add-in |
| `add-script-language` | add a script language with a host outside the core, on the model of the AngelScript and QuickJS hosts |
| `write-a-plugin` | write a plugin (widget types, text and image providers, functions for bindings and scripts) in C or Rust, linked in or loaded from a folder with hot reload |
| `add-language-binding` | add a binding as an rf-gen emitter from the shared spec model, with its coverage checks |
| `skin-a-ui` | theme variables, widget parts, dark and light, platform skins |
| `test-and-debug` | headless tests, goldens, random tests with a seed, the profiler, the inspector, the benches, the platform log |
| `contribute-to-renderfi` | the rules of this repository and the checks before a merge |
| `build-and-ship` | release builds for Linux, Windows, macOS, iOS, Android and the web, slim builds, size limits |

## The most important rules

- **Simple English** in all text: docs, comments, commit messages, error texts. Short sentences, no marketing words.
- **Spec first, then rf-gen.** Change `spec/renderfi.rfspec`, run `cargo run -p rf-gen`, never edit a generated file.
- **Lean core.** New features go into optional crates, Cargo features or examples. Building blocks come before widgets.
- **API shape**: one function and an info struct with enums. No family of functions per format.
- **Modern HTML and CSS only.** No table layout, no floats, no quirks.
- **Per-frame code skips invisible subtrees.** An idle app does no work. Performance first, then simplicity.
- **No dependencies from crates.io** in the library.
- **The docs are tested.** Code in the guide, the skills and `docs/parity.md` comes from real files (`// from: path#region`). After a change of an example run `RF_GUIDE_SYNC=1 cargo test --release -p renderfi --test guide`.
- **Goldens are a `.txt` and a `.hash` file.** Never commit a PNG. Never write goldens new (`RF_BLESS=1`) without a review of the difference.
- **Scripts have twins**: a script that a Windows user needs also has a `.ps1` and a `.cmd` file.
- **Agents do not touch the desktop**: no windows, no window control, no synthetic input, no real clipboard. Test headless. Kill only processes you started, by id.
- **Commits**: one per milestone, no co-author lines, no tool attribution. Nothing is released yet, so APIs change freely.

## The checks before a merge

```sh
cargo run -p rf-gen -- --check
cargo run -p rf-shadergen -- --check
cargo test --release --workspace
cargo clippy --workspace --all-targets -- -D warnings
scripts/check-apple.sh clippy
scripts/check_windows.sh clippy
scripts/check_web.sh clippy -- -D warnings
scripts/check_android.sh clippy
scripts/check_guide.sh
scripts/build_angelscript_example.sh
scripts/build_quickjs_example.sh
scripts/build_plugin_example.sh
scripts/check_templates.sh
scripts/check_features.sh size
scripts/check_warnings.sh
```

Run `sh scripts/bootstrap.sh` once after a clone (Windows: `scripts\bootstrap.cmd`). It gets the CPU renderer (fatmap). Only the tests and builds with the `cpu-renderer` feature need it: default builds are GPU only on every target.
