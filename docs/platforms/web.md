# The web

A renderfi app runs in a browser as WebAssembly. The window is a
`<canvas>` of a page, the renderer is WebGPU, and the same Rust program
also runs in a native window.

There are no crates and no generated bindings: the program is built for
`wasm32-unknown-unknown`, and one hand-written file, `web/renderfi.js`,
is the page's side.

**State: it runs with a real WebGPU, and no browser was opened.** The
hello app, the showcase, the game HUD and the modeler were built, started and drawn by
Deno's WebGPU (the wgpu library on Vulkan) in tests. The hello app's
pictures are the same as rf-vulkan's, pixel for pixel. Chrome, Firefox and
Safari have not shown a page yet: the DOM part of the loader (events, the
text field, the clipboard, drops, the file picker and downloads) is written from the specifications and
is the first thing to try. See "First run in a browser" at the end. The
file picker, drops of files and downloads are tested in a headless
Chromium with the modeler, and autofill with a sign-in probe
(`scripts/test_web_browser.sh`).

## Build and run

```sh
scripts/build_web.sh showcase        # or game-hud, modeler, web-hello, your package
python3 scripts/serve_web.py out/web/showcase
# open http://localhost:8000/
```

On Windows the scripts have the same names with `.cmd` (cmd.exe) or `.ps1`
(PowerShell), and the same arguments:

```bat
scripts\build_web.cmd showcase
python scripts\serve_web.py out\web\showcase
```

`build_web.sh <package> [binary]` writes `out/web/<package>/`:

| File | What |
|---|---|
| `index.html` | the page: a canvas that fills the window (`web/index.html`) |
| `renderfi.js` | the loader (`web/renderfi.js`), an ES module |
| `app.wasm` | the program |
| `assets/` | the package's `assets` folder, when it has one |

It needs a Rust toolchain with the standard library for
`wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`;
`scripts/web_env.sh` says where the scripts look, and `RF_TOOLCHAIN_BIN`
names one; on Windows `scripts\web_env.ps1` and `scripts\web_env.cmd` do
the same search and set `PATH` and `RUSTC` in the session that runs them). It runs `wasm-opt -Oz` when that is installed and skips the
step when not. `RF_WEB_PROFILE=release` builds faster than the default
profile `web` (the `dist` profile with `opt-level = "s"`).

`serve_web.py [folder] [port]` is Python's `http.server` with the MIME
type of `.wasm` and the COOP and COEP headers (for threads, later). It
listens on this machine only. WebGPU needs a secure page: `localhost` is
one; another machine's address needs https.

A page of your own:

```html
<canvas id="app" style="width: 800px; height: 600px"></canvas>
<script type="module">
  import { start } from "./renderfi.js";
  start({ wasm: "app.wasm", canvas: "app" });
</script>
```

The canvas has the size the page's CSS gives it; the app follows it.
`start` also takes a canvas element, or nothing (it then makes a canvas
that fills the page), and `imports`: functions for `extern "C"` imports
of your own program.

## Writing an app that runs in both

A browser never lets a program wait: there is no `wait_events` that
blocks, so an app cannot own a loop. Write the app as the parts of one
turn of the loop and give it to `rf_app::run`:

```rust
struct App { window: Option<rf_app::AppWindow> }

impl rf_app::App for App {
    fn init(&mut self, platform: &mut rf_platform::Platform) -> Result<(), rf_platform::Error> {
        let desc = rf_platform::WindowDesc::default();
        self.window = Some(rf_app::AppWindow::open(platform, &desc, make_ui(), None)?);
        Ok(())
    }
    fn event(&mut self, _: &mut rf_platform::Platform, event: rf_platform::Event) -> rf_app::Flow {
        let window = self.window.as_mut().unwrap();
        let actions = window.event(&event);
        // ... handle the actions ...
        rf_app::Flow::Continue
    }
    fn frame(&mut self, _: &mut rf_platform::Platform) -> rf_app::Flow {
        self.window.as_mut().unwrap().draw();
        rf_app::Flow::Continue
    }
    fn timeout(&self) -> Option<std::time::Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    rf_app::run(App { window: None }).unwrap();
}
```

- Native: `run` is the loop (`wait_events`, `begin`, `event` for each
  event, `frame`) and returns when a part answers `Flow::Exit`.
- Web: `run` calls `init`, hands the turn to the web backend and
  **returns at once**. The page then runs a turn after every DOM event,
  on every animation frame the frame clock asked for, and when a waker
  or the app's `timeout` fires. Code after `run` in `main` runs before
  the first frame: what must happen at the end belongs in `App::exit`.

`examples/web_hello` is the smallest such app. The showcase
(`apps/showcase`), the game HUD (`examples/game_hud`) and the modeler
(`apps/modeler`, see [its page](../guide/custom-widgets-modeler.md#the-modeler-in-a-browser)) are the same
programs natively and on the web.

Three more things differ from native code:

- **The clock.** `std::time::Instant::now()` panics in WebAssembly. Use
  `renderfi::time::Instant` (`rf_util::time`): it is the standard clock
  natively and `performance.now()` on the web. `renderfi::time::unix_time`
  is the wall clock. In renderfi itself, clippy forbids the standard
  clock (the workspace `clippy.toml`).
- **No threads.** `std::thread::spawn` panics. renderfi's own workers
  (image decoding, local asset reads) run on the calling thread on the
  web; network loads are asynchronous through `fetch`.
- **No environment, no files, no stderr.** `std::env::var` gives nothing,
  `std::fs` fails, and `println!` goes nowhere. A panic is written to the
  browser's console; `rf_platform::web::log` writes a line there.

## What works

| Part | On the web |
|---|---|
| Markup, CSS, layout, text shaping, animations, widgets | the same code as native |
| Renderer | WebGPU (`crates/rf-webgpu`) on the shared GPU builder: rectangles, borders, shadows, text, images, paths, clips, 2D and 3D transforms, styled boxes, render targets filled by a display list, and effect layers (filters with blur and colour matrices, blend modes, masks, group opacity, `backdrop-filter` with its cache), in the same render passes and copies as on Vulkan |
| Window | the canvas; size from a `ResizeObserver`, scale from `devicePixelRatio` |
| Safe area | the page's own `env(safe-area-inset-*)`, read from a hidden element; CSS `env()` in the UI gets these values |
| Pointer | pointer events with capture. `pointerType` and `pointerId` go with each event: a finger and a pen go through renderfi's touch model (a drag scrolls and flings, a tap clicks at once, a long press is a right click, two fingers pinch or scroll, `:hover` does not stick: [Touch and pens](../guide/markup.md#touch-and-pens)). The canvas has `touch-action: none`, so the browser itself does not scroll, zoom or wait for a double tap |
| Wheel | pixels, lines and pages (`deltaMode`) |
| Keyboard | `key` and `code` to `rf_platform::Key` (`keycode::web_key`); on a Mac, Command is reported as Ctrl so shortcuts are the same everywhere |
| Autofill | while a field with an `autocomplete` field name (or a password field) is edited, a hidden `<form>` has a real `<input>` for each field of its form, over the drawn field; the edited one has the keyboard focus instead of the textarea, so the browser and its password manager fill the login in and offer to save it after a submit ([autofill.md](../guide/autofill.md#on-the-web)). Tested in a headless Chromium; the browser's own list and "Save password?" only by hand ([Autofill by hand](#autofill-by-hand)) |
| Text and IME | a hidden `<textarea>` has the focus: `input` and composition events. Its `inputmode` is `none` until the app edits text, so a phone shows no keyboard. A tap on a text field turns text input on while the page still handles the tap (rf-app does it at once), and the loader focuses the textarea again inside that `pointerup` (and `touchend` for iOS): browsers open the on-screen keyboard only for a focus inside a tap's own event |
| Emoji and other scripts | what the app's fonts lack, the browser draws with its own fonts (see "Fonts, emoji and other scripts" below) |
| Cursor | the CSS `cursor` of the canvas |
| Clipboard | text: `navigator.clipboard`; Ctrl+V uses the `paste` event (no permission question) |
| Drops | text, and files as `blob:` URLs in a `text/uri-list` (the name after `#`); a `drop-accept="files"` target gets these URLs as its paths |
| File dialogs | rf-services: an open dialog is the page's file picker (`<input type="file">`), its files come as the same `blob:` URLs; a save dialog answers at once with the suggested name and `rf_services::write_file` downloads the bytes; no folders, no notifications. Sharing (`Services::share`) is `navigator.share` where the browser has it (`rf_services::can_share()`), with the `blob:` files of the picker as `File`s; call it while a click or a key is handled; a cancel is `Failed` |
| Device tilt | CSS `env(device-tilt-x)`, `env(device-tilt-y)`: `deviceorientation` events while a style reads the tilt (see [The device's tilt](#the-devices-tilt)) |
| Appearance | `prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast`, `prefers-reduced-transparency` (where the browser has it), and the pointing devices: the page's own `(pointer)`, `(hover)`, `(any-pointer)` and `(any-hover)`, with change listeners, are what the UI's `@media` sees (a phone: `(pointer: coarse)` and `(hover: none)`) |
| Frame clock | `requestAnimationFrame`; an idle page asks for no frames |
| Assets | a bundle in the program (`rf_bundle`), or `fetch`: `ui.set_assets(HttpAssets::new())` loads paths relative to the page, `ui.set_url_source(HttpAssets::new())` loads URLs |
| Pointer lock, full screen | the browser's (it only gives them after a click) |
| Screen readers | a hidden copy of the accessibility tree in the page, with ARIA roles (see below) |
| Sound | rf-audio's Web Audio host: one `AudioContext`, an `AudioWorklet` per output stream that the page's main thread fills, about 40 ms ahead; the context's rate (see [Sound](#sound)) |

### The device's tilt

CSS `env(device-tilt-x)` and `env(device-tilt-y)` ([the device's tilt](../guide/css.md#the-devices-tilt)) come from the page's `deviceorientation` events. The loader listens only while a style of the app reads the tilt, sends at most 30 events a second to the program, and gives the screen's turn (`screen.orientation.angle`) with them.

- **Chrome and Firefox on Android** send the events without a question.
- **iOS Safari** (and every browser on iOS) sends them only after the user allowed them, and the page may ask only inside a tap (`DeviceOrientationEvent.requestPermission`). So the loader asks at the first tap on the canvas after a style began to read the tilt, and Safari shows its question. Until the user says yes, and when the user says no, `env()` gives its fallback (0 without one).
- The events need a secure page (`https://`, or `localhost`).
- A desktop browser has no sensor: no events come, and `env()` gives its fallback.

### The page's life

The page tells the app about its life (`rf_platform::Lifecycle`, see [the guide](../guide/app-lifecycle.md)) through events of the document and the window, which the loader `web/renderfi.js` passes on:

| change | from |
|---|---|
| `Hidden`, `Shown` | `visibilitychange` (and a page that starts hidden) |
| `Freeze`, `Resume` | `freeze` and `resume`; `pagehide` into the back-forward cache and `pageshow` out of it |
| `QuitRequested` | `beforeunload`, or `pagehide` when no `beforeunload` came (phones). With `Platform::set_prevent_quit(true)`, `beforeunload` calls `preventDefault`: the browser asks the user. |
| `Online`, `Offline` | `online` and `offline`; `Platform::online` reads `navigator.onLine` |

The app's turn runs inside the page's event, so a save on `QuitRequested` (to `localStorage`) is done before the page goes. `rf_app::SavedState` keeps its values in `localStorage` under `renderfi.saved-state.<app>`.

### Sound

rf-audio (an optional crate) plays through Web Audio: `Host::new()` gives
the `WebAudio` host, with one output, `web-output`. The details and the
reasons are in [audio.md](../audio.md#the-web).

- **The first gesture.** A browser plays no sound before the user did
  something in the page. The page's `AudioContext` is made when the
  first stream opens and starts suspended; the loader resumes it at the
  first pointer down, pointer up, key down or touch end anywhere in the
  page. A sound asked for before that plays silently (it is dropped, not
  kept for later), with no error.
- **The design.** An `AudioWorklet` plays from a queue that the main
  thread fills: the program's memory cannot be shared with the worklet
  without the headers `Cross-Origin-Opener-Policy` and
  `Cross-Origin-Embedder-Policy`, which GitHub Pages cannot send. The
  app's audio callback runs on the main thread, in buffers of 256 frames.
- **Latency.** The queue holds about 40 ms, so a frame that drops makes
  no gap. `StreamInfo::latency_frames` adds the browser's own output
  latency: about 56 ms in all in headless Chromium on Linux.
- **The rate** is the context's (often 48000 or 44100 Hz); the stream
  reports it, and the mixer resamples clips.
- **A hidden tab** plays on or stops as the browser decides; the host
  never resumes the context by itself.
- It needs a secure page (`https://` or `localhost`). There is no input
  (microphone) yet.

### Fonts, emoji and other scripts

A page cannot read the fonts of the machine, so the program has only the
fonts it brings (the bundled Noto Sans covers Latin, Greek and Cyrillic).
The rest the browser draws:

- Layout finds each grapheme cluster that no font of the app has, and
  each emoji that no colour font has. A cluster stays one unit: an emoji
  sequence with joiners (👩‍💻), a flag (🇳🇴), a skin tone (👋🏽), a keycap
  (1️⃣). It becomes one glyph of the *cluster fallback*
  (`FontCollection::set_cluster_fallback`, `crates/rf-app/src/web_text.rs`).
  Letters of one word with no break between them (an Arabic or Hebrew
  word) become one glyph, so the browser joins them; the caret still stops
  between the letters, and lines break only where the text can break.
- The browser measures the glyph once (`measureText` on an
  `OffscreenCanvas`, at 100 px) for its advance, and draws it when the
  renderer needs it, at the size in device pixels (whole pixels up to 48,
  then steps of 4). The pixels go into the colour glyph atlas, as an
  emoji picture of a font does. An idle page calls nothing.
- The fonts: for emoji `"Apple Color Emoji", "Segoe UI Emoji", "Noto
  Color Emoji"`, then `system-ui, sans-serif`; for other text the other
  way round (`ui-monospace, monospace` for mono text), with the weight and
  slant of the text. The text's own `font-family` is not passed on: the
  page has the app's fonts only inside the program.
- Emoji keep their own colours and follow `opacity`. Other text is drawn
  in the text colour.
- A browser without `OffscreenCanvas` keeps the boxes of missing glyphs.
- Typed text, the IME and paste pass emoji whole: the text goes to the
  program as UTF-8, and a half of a character (a high surrogate at the
  end of an `input` event) waits for its other half.

What it costs: a new glyph is one `measureText` when it is laid out and
one draw (`fillText` and `getImageData`) per size and colour. In headless
Chromium on Linux an emoji took about 0.5 ms to measure and 0.2 ms to draw
at 34 px, and its pixels take about 8 KB of the colour atlas. Text
that the app's fonts have costs nothing more.

## Limits

- **WebGPU only.** There is no CPU renderer in the web build (fatmap is
  not compiled for it). A browser without WebGPU gets a message in the
  canvas ("This browser has no WebGPU ...") and the program does not start.
- **Glyph and path sprites** are drawn by a small rasterizer in Rust
  (`rf-render/src/raster.rs`), not by fatmap. Fills, strokes (joins, caps,
  dashes) and gradients work. Edge pixels can differ a little from the
  native ones (in the test pictures they do not).
- **Colour glyphs**: picture fonts (`CBDT`, `sbix`) and layered fonts
  (`COLR` version 0 and 1, drawn in Rust: `rf-render/src/color_glyph_paint.rs`)
  work. SVG colour fonts are not drawn: they need fatmap.
- **No LCD text**: a browser does not tell the layout of the screen's
  stripes, and the blend needs an optional WebGPU feature.
- **3D scenes** (`set_target_scene`) are drawn by the built-in 3D pipeline
  as on Vulkan: depth buffer, 4x MSAA (or one sample with `samples: 1`),
  every draw style, base color textures and materials with their five
  maps. The multisampled and depth textures are made for each size of
  view (a WebGPU pass needs all its textures of one size). A texture
  larger than 8192 texels on a side is not made: the mesh is drawn in its
  plain color, with one warning in the console.
- A render target has one mip level: shown smaller than it is, it is
  filtered from its full size.
- **Masks and other vector paths** go through the Rust rasterizer above,
  so a mask with a gradient can differ from the native picture by a step
  of 1 or 2 in a few pixels. The GPU part of effects is the same.
- **No system fonts.** A page cannot read the fonts of the machine. Ship
  the fonts (the bundled Noto Sans with `default-fonts`, or `add_font_file`).
  What they lack the browser draws (see "Fonts, emoji and other scripts"):
  such glyphs are pictures from the browser's fonts, so
  `font-variation-settings` and `font-feature-settings` do not reach them.
- **Threads**: none. Large images decode on the page's thread.
- **One window**: popups (`WindowDesc::popup`) and second windows fail to
  open; menus and tooltips that use in-window layers work.
- **Screen readers** read a copy of the tree in the DOM (see "Screen
  readers" below). It is not tested in a real browser with a real screen
  reader yet.
- **IME**: the composed text and its end arrive; the DOM does not tell
  where the caret is inside it (it is shown at the end). The candidate
  window opens at the place `set_ime_cursor_area` gave.
- **Clipboard**: text only goes to the browser; other formats stay inside
  the page. Reading without the paste keys asks the user's permission.
- **Drags out of the page** do not start (a canvas gets no `dragstart`).
- **The developer tools** (profiler, inspector) are left out of the web
  builds of the apps: they use threads, sockets and files.
- **The C API** is not built for the web. `rfRun` already has the shape
  the web needs (the app gives a frame function).
- **Environment variables** (`SHOWCASE_DEMO`, `RF_SKIN`, ...) do not exist in a
  browser: the defaults apply. The showcase takes its first demo from the
  page's address instead: `index.html?demo=text/math`.

## Screen readers

A canvas is one opaque element to a screen reader. So the loader keeps a
hidden copy of the app's accessibility tree in the page: one element per
node, with its ARIA role and attributes (`aria-label`, `aria-checked`,
`aria-expanded`, `aria-selected`, `aria-valuenow`, ...), placed exactly
over the place where the app draws the node. The browser gives this copy
to the screen reader (NVDA, JAWS, VoiceOver, TalkBack, Orca).

- **Turn it on.** The app needs rf-app's `accessibility` feature and
  `rf_app::accessibility` (as on the desktop). The copy costs nothing until
  it is turned on: the page then has one hidden button, "Turn on screen
  reader support", which a screen reader finds first. Pressing it builds
  the copy. The loader's option forces it on or off:
  `start({ wasm, canvas, accessibility: "on" })` (`"auto"` is the default,
  `"off"` leaves no button). `accessibilityLabel` changes the button's text.
- **What a screen reader can do.** Read and move through the copy; click
  (press, toggle, open and close, start editing); move the focus; change a
  slider (a slider with a known range is an `<input type=range>`); type in
  a text field (a real `<input>` or `<textarea>`, which also shows the
  caret and selection). Live regions of the app (`status`, `alert`) are
  said through two hidden live regions of the page.
- **Focus and keyboard.** When the app's focus moves, the element of the
  node gets the DOM focus (when the app had the keyboard). Keys on the copy
  go to the app as keys on the canvas do, so Tab, the arrows and shortcuts
  work the same. Typed text and the IME go to the app; the text field then
  shows the app's own text again.
- **Cost.** After the first build each snapshot of the tree becomes only
  the edits it needs (a JSON array, applied in one call). Snapshots during
  animations are held back as on the desktop; a timer of the page sends
  the last one.

The code: `crates/rf-access/src/backend/web.rs` and `web_map.rs` (what the
copy says, the edits, the events), and `screenReader` in `web/renderfi.js`.

## Size

A page downloads the program before it starts, so the web builds are
kept small. `scripts/build_web.sh` prints these numbers (the `web`
profile: LTO, one codegen unit, no symbols, `opt-level = "s"`; no
`wasm-opt`; gzip -9; 2026-11-27):

| Build | What is in | `app.wasm` | gzipped |
|---|---|---|---|
| events probe (`web-events`) | the window backend and `rf_app::run`, no UI | 117 KB | 49 KB |
| hello, font fetched (`web-hello --no-default-features`) | the core, PNG; one font file comes from the page (622 KB, 314 KB gzipped, kept in the browser's cache) | 1.92 MB | 0.74 MB |
| hello (`web-hello`) | the core with the three bundled fonts, PNG | 3.76 MB | 1.68 MB |
| game HUD (`game-hud`) | the core with the bundled fonts and animations, its own native widget | 3.87 MB | 1.72 MB |
| showcase (`showcase`, 2026-11-30, after `wasm-opt -Oz`) | every demo: the core with the bundled fonts, bidi, components, the HTML preset, animations, contenteditable; every widget group; the JPEG, GIF and WebP decoders, rf-math with its math font (734 KB), rf-charts, rf-markdown, rf-app-kit, rf-store, rf-net | 9.47 MB | 4.24 MB |
| modeler (`modeler`, 2026-11-30, after `wasm-opt -Oz`) | renderfi's default features, every widget group, the timeline, rf-app-kit; no developer tools, no screen reader bridge | 8.15 MB | 3.50 MB |

What the numbers say:

- **The bundled fonts are half of a small app**: three Noto faces, 1.85 MB
  of data that gzip only halves. The hello app without them is 1.92 MB.
- **The engine is about 1.6 MB of code** (0.6 MB gzipped) in the smallest
  app: `renderfi` 0.5 MB, the Rust standard library with its hash map
  0.9 MB, markup and CSS 0.2 MB, text 0.15 MB, layout 0.1 MB, PNG and
  inflate 0.07 MB, the GPU builder with the sprite rasterizer 0.07 MB, SVG
  0.06 MB. (Shares of a `release` build, which is larger in all parts.)
- **The web parts are small**: rf-webgpu 15 KB, the window backend 17 KB,
  `fetch` 11 KB, the loader `renderfi.js` 20 KB as text.
- **`opt-level = "s"` saves 17%**: the hello app is 4.48 MB with the
  `dist` profile (`opt-level = 3`) and 3.72 MB with `web` (measured
  before the last merge; both grew a little since).
- **Features count**: the showcase with every feature of renderfi and
  rf-widgets was 5.33 MB (2.22 MB gzipped), and 4.64 MB (1.98 MB) with
  the ones it used, at the same commit (before the tree demo).

`node web/tests/size.mjs out/web/<app>/app.wasm` lists the code by crate
and the largest functions (build with `RF_WEB_PROFILE=release`, which
keeps the names).

### A slim web build

```toml
[dependencies]
# no `default-fonts`: the fonts come from the page (below);
# no `system-fonts`, `color-emoji`: a page cannot read the machine's fonts;
# no `images`: PNG is always in, add `jpeg` or `webp` when the app shows them;
# add `animations`, `bidi`, `components`, `html-preset` when the app uses them
renderfi = { path = "...", default-features = false }
# no `tools`: they need threads, sockets and files; add `accessibility`
# for screen readers (see "Screen readers")
rf-app = { path = "...", default-features = false }
# only the widget groups the app uses
rf-widgets = { path = "...", default-features = false, features = ["basic"] }
```

An app that also builds natively keeps the full set there with a second
table, as `apps/showcase/Cargo.toml` does:

```toml
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
renderfi = { path = "..." }
rf-app = { path = "..." }
```

Fonts from the page instead of the program (`examples/web_hello` without
its `bundled-fonts` feature does this; `web.files` in the package lists the
files `build_web.sh` puts next to the page):

```rust
ui.set_assets(renderfi::HttpAssets::new());   // paths are relative to the page
rf_app::wake_on_assets(&mut ui, platform);    // the loop wakes when a file is there
ui.load_file("fonts/NotoSans-Regular.ttf")?;
// later, after a draw:
for event in ui.asset_events() {
    if let renderfi::AssetEvent::File { data: Ok(bytes), .. } = event {
        let font = ui.fonts_mut().add(renderfi::Font::from_bytes(bytes.to_vec())?);
        ui.fonts_mut().set_fallbacks(vec![font]);
        ui.set_font_set(renderfi::FontSet::new(font, font, font));
    }
}
```

The text shows when the font has arrived; until then the page shows the
boxes without text. The browser caches the font file apart from the
program, so a new build of the app does not download it again.

## How it is put together

| Piece | Where |
|---|---|
| The clock | `crates/rf-util/src/time.rs` |
| The window backend | `crates/rf-platform/src/backend/web/mod.rs` |
| The key table | `crates/rf-platform/src/keycode.rs` (`web_key`) |
| `fetch` | `crates/rf-http/src/web.rs`, `HttpAssets` |
| The app runner | `crates/rf-app/src/run.rs` |
| The WebGPU renderer | `crates/rf-webgpu` (`js.rs`: the calls; `renderer.rs`, `targets.rs`) |
| The shaders | `shaders/wgsl/ui.vert.wgsl`, `ui.frag.wgsl` (made from the GLSL by rf-shadergen) |
| The sprite rasterizer | `crates/rf-render/src/raster.rs` |
| Sound | `crates/rf-audio/src/device/web.rs`, `audioImports` in `web/renderfi.js` |
| The loader | `web/renderfi.js`, `web/index.html` |

The program and the page talk through plain C functions. The program
imports `env.rf_*` (the clock, `rf_web_*` for the window, `rf_http_fetch`,
`rf_gpu_*` for WebGPU) and exports `rf_web_*` (one per kind of DOM event)
and `rf_http_fetch_done`. Text and bytes go through the program's memory
(`rf_web_alloc`).

WebGPU objects live in a table of the loader and Rust names them by
number. An object is made from the JSON of its WebGPU descriptor, so the
loader has no code per pipeline or layout and rf-webgpu has none per
kind of object. The loader takes the GPU device before the program
starts, because that needs a promise.

## The demo site

The web apps are on the website: <https://www.renderfi.com/demos/>. The
workflow `.github/workflows/web-demos.yml` builds the site on each push to
`master` and puts it on GitHub Pages. It runs the same script as a local
build:

```sh
scripts/build_pages.sh                    # Windows: scripts\build_pages.cmd
python3 scripts/serve_web.py out/pages    # then open http://localhost:8000/
```

`scripts/build_pages.sh [folder ...]` (or `--site-only`, for the pages alone) builds the apps of `site/apps.txt`
with `scripts/build_web.sh` and writes `out/pages/`: the landing page
(`site/index.html` and `site/style.css`), the pictures of `docs/images`,
the `CNAME` file of the domain, and `demos/` with a page of cards and one
folder per app. `site/build.py` makes the pages: it fills in the code
samples from the real files and the benchmark table and the gallery from the README.
Each line of `site/apps.txt` is one app: its folder, its package, whether it must
build (`required`) or is left out when it does not (`optional`), a picture
of `docs/images`, a title and a short text. To add an app to the site, add
one line. The site needs neither fatmap nor Deno.

## Tests

```sh
scripts/check_web.sh          # type-check the web build
scripts/check_web.sh clippy
scripts/test_web.sh           # build and run the apps without a browser
```

```bat
rem Windows (cmd.exe; in PowerShell the .ps1 files)
scripts\check_web.cmd
scripts\check_web.cmd clippy
scripts\test_web.cmd
```

In PowerShell write a `--` for cargo in quotes, because PowerShell takes a
bare one away: `scripts\check_web.ps1 clippy '--' -D warnings`.

`test_web.sh` (see `web/tests/`) runs each app in Node or Deno with a
host of the test in the place of the page:

- a probe app writes every event it gets; the test sends what the loader
  sends for DOM events (pointer, wheel, keys, text, IME, focus, clipboard,
  drops, size and scale, the look) and checks each `rf_platform::Event`
  and each call the app makes on the page (`web/tests/events.mjs`);
- the app starts, takes pointer, wheel and key input through the
  exported functions, and draws, with no warning and no error;
- for the hello app, the bytes it gives the GPU (instances, clips, draw
  calls) are compared with the native GPU builder's for the same UI and
  input: equal bytes mean markup, CSS, layout, shaping, input and batching
  give the same result in WebAssembly;
- the hello app without its fonts fetches the font file through the
  test's host: `fetch`, the asset system and the wake-up work together;
- with Deno, which has a real WebGPU: the shaders compile, every frame of
  every app is drawn with no validation error, and the hello app's pixels
  are compared with rf-vulkan's picture of the same frames (they are the
  same). Pictures of the showcase and the game HUD are saved in
  `out/web/test/` to look at;
- the showcase's demos of math, charts, Markdown, forms, the store,
  requests, image files and fonts are opened one by one by the page's
  address (`web/tests/demos.mjs`; the store and the requests demo also
  get a click on their first button): each draws, with no warning in the
  console and no WebGPU validation error;
- the effects gallery (`examples/web_effects`, the page of
  `examples/effects`) is drawn by Deno's WebGPU at rest, after the control
  morphs into a pill that blurs what is behind it, and after the card
  turns over in 3D, then two demos of the showcase (the cube in 3D, and
  dashed, dotted and per-side borders). Each picture must have the same bytes as rf-vulkan's
  (`examples/web_effects/examples/web_effects_reference.rs`), except inside the boxes
  of vector paths, which the two builds rasterize with different code
  (the two masks and the carousel's arrows: there less than 1% of the
  pixels may differ). Blur, backdrop, blend modes, masks, opacity, 3D and
  styled boxes come out byte for byte the same (`web/tests/effects.mjs`).
- the 3D test views (`web-3d-views`, the second program of
  `examples/web_3d`: six scenes of the built-in 3D pipeline with every
  draw style, textures with each wrap and filter, materials with all five
  maps, alpha mask and blend, double sided faces, an orthographic camera,
  4x MSAA and one sample) are drawn by Deno's WebGPU. The picture must
  have the same bytes as rf-vulkan's
  (`examples/web_3d/examples/web_3d_reference.rs`, `web/tests/scene3d.mjs`).
- the 3D demo of the site (`web-3d`, a product viewer) runs the smoke
  test; its first picture must show the shape (at least 8000 colors).

- screen reader support: the showcase, built with rf-app's
  `accessibility` feature (`showcase-access`), runs with the loader's own
  DOM host on a small fake DOM. The test turns the copy on with its
  button and checks roles and names, that a click of the "screen reader"
  reaches the app, that the focus follows the app and Tab works on the
  copy, typing in a text field of the copy, a new slider value, and that
  the status line is said in the polite live region (`web/tests/access.mjs`).
- touch: the same build gets the DOM pointer events a phone sends
  (`pointerType: "touch"`, a `pointerId`) on the canvas. A finger drag
  scrolls the demo list (and flings on) without opening a demo, a tap
  opens a demo, and a tap on the filter field turns `inputmode` to `text`
  and focuses the hidden textarea again inside the tap, so typed text
  reaches the field (`web/tests/touch.mjs`). `web/tests/events.mjs`
  checks that touch and pen events become `Event::Pointer` with their id.

- files: the modeler runs with the loader's own file picker on a small
  fake DOM. File > Open (with the mouse) and Ctrl+O must open the picker
  while the page's input event runs: a browser shows a picker only then
  ("user activation"), not from a later frame or a timer. The picker's
  `change` event with a GLB must load the model and draw a new frame with
  no more input; a GLB dropped onto the outliner loads too; File > Save
  gives a download with the scene (`web/tests/files.mjs`).

`scripts/test_web_browser.sh` (`.ps1`, `.cmd`) does the same in a real
browser: headless Chromium (no window), driven through the DevTools
protocol by Deno (`web/tests/browser.mjs`). It clicks File > Open, answers
the browser's own file picker with a GLB, drops a GLB onto the outliner,
saves (a real download), presses Ctrl+O, and fails on an error in the
console. Pictures of each step are in `out/web/test/browser/`. Without
Deno or Chromium it is skipped.

The same script runs `web/tests/autofill.mjs` on the autofill probe
(`web-autofill`, a program of `examples/web_hello`: a sign-in form with a
read-only field, a user name and a password, and a note without
`autocomplete`). In the headless Chromium it checks that the note takes
text through the textarea and makes no `<form>`; that a click on the user
name makes the `<form>` with one input per field (type, `autocomplete`,
`name`, `readonly`, over the drawn field, nearly transparent, no pointer
events) and gives the user name's input the keyboard focus; that text
typed fast (`Input.insertText`, key events, Backspace) reaches the field
with no lost or doubled letter; that values set the way a browser fills
them (`value` and an `input` event, also into an input without the focus)
fill the fields and make them `:autofill`, and a fill of the read-only
input is put back; that Tab moves the keyboard focus to the password's
input and End moves the caret there; that Escape (`finish_autofill(false)`)
empties and removes the form; and that Enter sends the form: one `submit`
event, stopped, with the values, then the `<form>` is gone and the
textarea has the focus again.

It also runs `web/tests/audio.mjs` on the audio probe (`web-audio`, a
program of `examples/web_hello`: rf-audio's mixer plays a quiet 440 Hz
tone). A script that runs before the loader puts an `AnalyserNode` after
every `AudioWorkletNode`. The test checks that the stream has the
context's rate, that before a gesture the context is suspended and
nothing plays, and that after a click on the canvas the worklet plays the
tone for a second with no break.

What no test covers: the rest of the DOM side of `renderfi.js` in a real
browser (the browser's own pointer and key events beyond the clicks
above, `navigator.clipboard`), a real phone's keyboard, a real screen reader on
the copy, and the browser's own autofill list and "Save password?" (see
[Autofill by hand](#autofill-by-hand)).

### Autofill by hand

A headless browser shows no autofill list and asks nothing about
passwords. Try these in a browser window with a saved login for the
page's address (for example `http://localhost:8000/`; Chrome and Safari
also keep logins for `localhost`):

```sh
RF_WEB_NAME=web-autofill scripts/build_web.sh web-hello web-autofill
python3 scripts/serve_web.py out/web/web-autofill
```

1. Chrome: click the user name field. The list of saved logins shows
   under the field (or after the first letter). Pick one: the user name
   and the password fill in and get the `:autofill` color.
2. Type a new user name and password, press Enter. Chrome asks "Save
   password?" (the key icon in the address bar). Save; reload; the login
   is offered.
3. Press Escape in a half-filled form (the probe ends it without a
   submit): nothing is offered for saving.
4. Safari on a Mac: the same, with the key button in the field and
   "Would you like to save this password?" after Enter.
5. Firefox: the same (its list and the key icon).
6. A password manager extension (1Password, Bitwarden): it finds the two
   fields, fills them, and offers to save after Enter.
7. A phone (Chrome on Android, Safari on iOS): tap the user name field.
   The keyboard comes up with the saved logins above it. Tab with the
   keyboard's arrows or tap the password field: the keyboard stays up
   (it does not close and open again).
8. Type with an IME (Japanese, Chinese) in the user name field: the
   composed text shows in renderfi's field, and the end result stays.
9. The note field (no `autocomplete`): no list shows, and typing works as
   before.

The WGSL shaders are made from the GLSL ones by rf-shadergen
(`cargo run -p rf-shadergen`; `cargo test -p rf-shadergen` fails when they
are not current). `cargo test -p rf-d3d12 --test shader_sync` checks that
they have the functions and constants of the GLSL ones, with the same
TRANSFORMS and EFFECTS parts. The 3D shaders (`mesh3d.vert.wgsl`,
`mesh3d.frag.wgsl`, `mesh3d.material.frag.wgsl`) are made from the GLSL
ones too, with their variants MATERIAL and TEXTURED. The scripts skip, with
a note, on a machine without the target, Node or Deno.

## First run in a browser

Not done yet (no browser window was opened while this was written). Try
in this order and note what fails:

1. `scripts/build_web.sh web-hello`, serve, open the page in Chrome: the
   hello page shows, the button reacts to hover and click.
2. The showcase: pick demos, type in the CSS editor (text input, IME),
   copy and paste (Ctrl+C, Ctrl+V), scroll with a wheel and a touchpad.
   Make the window narrower than 720 px: the list of demos goes into a
   drawer behind the menu button and the code into a sheet, as on a phone.
3. Resize the window, zoom the page (the scale changes), move it to a
   screen with another scale.
4. The game HUD: play it (W A S D, aim and fire with the mouse, Q E Space,
   R, Escape, Tab, 1 to 0 and the wheel for the weapons, M to mute), the
   pointer in the menus and on the sound button. Its sounds start with the
   first key or click.
5. Firefox and Safari; a phone (touch, the on-screen keyboard: a field low
   on the page slides above the keyboard as it comes up, and the page does
   not jump when it goes).
6. A browser without WebGPU: the message shows.
7. The 3D demo: `scripts/build_web.sh web-3d`, serve, open. A gold knot
   turns slowly. Drag (mouse and finger) turns the camera, the wheel and
   a pinch zoom, the glass panel picks the material, the roughness, the
   shape and the environment. The picture is sharp at 100, 125, 150 and
   200 % page zoom. With Auto-rotate off and no input the readout says
   "idle" and no frames are drawn. It must look like
   `cargo run --release -p web-3d` in a native window.
8. The modeler: `scripts/build_web.sh modeler`, serve, open. Orbit the
   views, select and move the cube with the gizmo, File > Open a `.glb`
   (and a `.gltf` with its `.bin`), drop a file on the outliner, Save
   (a download), play the animation.
