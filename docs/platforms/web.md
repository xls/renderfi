# The web

A renderfi app runs in a browser as WebAssembly. The window is a
`<canvas>` of a page, the renderer is WebGPU, and the same Rust program
also runs in a native window.

There are no crates and no generated bindings: the program is built for
`wasm32-unknown-unknown`, and one hand-written file, `web/renderfi.js`,
is the page's side.

**State: it runs with a real WebGPU and no browser was opened.** The apps
were built, started and drawn by Deno's WebGPU (the wgpu library on
Vulkan) in tests, and the hello app's pictures match rf-vulkan's. Chrome,
Firefox and Safari have not shown a page yet: the DOM part of the loader
(events, the text field, the clipboard, drops) is written from the
specifications and is the first thing to try. See "First run in a
browser" at the end.

## Build and run

```sh
scripts/build_web.sh showcase        # or game-hud, web-hello, your package
python3 scripts/serve_web.py out/web/showcase
# open http://localhost:8000/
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
names one). It runs `wasm-opt -Oz` when that is installed and skips the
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
(`apps/showcase`) and the game HUD (`examples/game_hud`) are the same
programs natively and on the web.

Three more things differ from native code:

- **The clock.** `std::time::Instant::now()` panics in WebAssembly. Use
  `renderfi::time::Instant` (`rf_util::time`): it is the standard type
  natively and `performance.now()` on the web.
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
| Renderer | WebGPU (`crates/rf-webgpu`) on the shared GPU builder: rectangles, borders, shadows, text, images, paths, clips, transforms, render targets filled by a display list |
| Window | the canvas; size from a `ResizeObserver`, scale from `devicePixelRatio` |
| Pointer | pointer events with capture (mouse, pen, one touch) |
| Wheel | pixels, lines and pages (`deltaMode`) |
| Keyboard | `key` and `code` to `rf_platform::Key` (`keycode::web_key`); on a Mac, Command is reported as Ctrl so shortcuts are the same everywhere |
| Text and IME | a hidden `<textarea>` has the focus: `input` and composition events |
| Cursor | the CSS `cursor` of the canvas |
| Clipboard | text: `navigator.clipboard`; Ctrl+V uses the `paste` event (no permission question) |
| Drops | text, and files as `blob:` URLs in a `text/uri-list` (the name after `#`) |
| Appearance | `prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast` |
| Frame clock | `requestAnimationFrame`; an idle page asks for no frames |
| Assets | a bundle in the program (`rf_bundle`), or `fetch`: `ui.set_assets(HttpAssets::new())` loads paths relative to the page, `ui.set_url_source(HttpAssets::new())` loads URLs |
| Pointer lock, full screen | the browser's (it only gives them after a click) |

## Limits

- **WebGPU only.** There is no CPU renderer in the web build (fatmap is
  not compiled for it). A browser without WebGPU gets a message in the
  canvas ("This browser has no WebGPU ...") and the program does not start.
- **Glyph and path sprites** are drawn by a small rasterizer in Rust
  (`rf-render/src/raster.rs`), not by fatmap. Fills, strokes (joins, caps,
  dashes) and gradients work; the pixels on edges differ a little from
  the native ones. Strokes under a transform that scales x and y by
  different amounts keep the right shape.
- **Colour glyphs**: picture fonts (`CBDT`, `sbix`) work. Vector colour
  fonts (`COLR`, SVG) are not drawn: they need fatmap.
- **No LCD text**: a browser does not tell the layout of the screen's
  stripes, and the blend needs an optional WebGPU feature.
- **No 3D scenes yet** (`set_target_scene` leaves the target empty), and a
  render target has one mip level.
- **No system fonts.** A page cannot read the fonts of the machine. Ship
  the fonts (the bundled Noto Sans with `default-fonts`, or `add_font_file`).
- **Threads**: none. Large images decode on the page's thread.
- **One window**: popups (`WindowDesc::popup`) and second windows fail to
  open; menus and tooltips that use in-window layers work.
- **Accessibility**: nothing is exposed to screen readers. A canvas is
  one opaque element; a DOM mirror of the access tree is not written.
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
- **Environment variables** (`RF_DEMO`, `RF_SKIN`, ...) do not exist in a
  browser: the defaults apply.

## Size

@SIZES@

## How it is put together

| Piece | Where |
|---|---|
| The clock | `crates/rf-util/src/time.rs` |
| The window backend | `crates/rf-platform/src/backend/web/mod.rs` |
| The key table | `crates/rf-platform/src/keycode.rs` (`web_key`) |
| `fetch` | `crates/rf-http/src/web.rs`, `HttpAssets` |
| The app runner | `crates/rf-app/src/run.rs` |
| The WebGPU renderer | `crates/rf-webgpu` (`js.rs`: the calls; `renderer.rs`, `targets.rs`) |
| The shaders | `shaders/wgsl/ui.vert.wgsl`, `ui.frag.wgsl` |
| The sprite rasterizer | `crates/rf-render/src/raster.rs` |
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

## Tests

```sh
scripts/check_web.sh          # type-check the web build
scripts/check_web.sh clippy
scripts/test_web.sh           # build and run the apps without a browser
```

`test_web.sh` (see `web/tests/`) runs each app in Node or Deno with a
host of the test in the place of the page:

- the app starts, takes pointer, wheel and key input through the
  exported functions, and draws;
- for the hello app, the bytes it gives the GPU (instances, clips, draw
  calls) are compared with the native GPU builder's for the same UI and
  input: equal bytes mean markup, CSS, layout, shaping, input and batching
  give the same result in WebAssembly;
- with Deno, which has a real WebGPU: the shaders compile, every frame is
  drawn with no validation error, and the hello app's pixels are compared
  with rf-vulkan's picture.

`cargo test -p rf-d3d12 --test shader_sync` checks that the WGSL shaders
have the functions and constants of the GLSL ones. The scripts skip, with
a note, on a machine without the target, Node or Deno.

## First run in a browser

Not done yet (no browser window was opened while this was written). Try
in this order and note what fails:

1. `scripts/build_web.sh web-hello`, serve, open the page in Chrome: the
   hello page shows, the button reacts to hover and click.
2. The showcase: pick demos, type in the CSS editor (text input, IME),
   copy and paste (Ctrl+C, Ctrl+V), scroll with a wheel and a touchpad.
3. Resize the window, zoom the page (the scale changes), move it to a
   screen with another scale.
4. The game HUD: keys (Escape, Tab, Q E R), the pointer in the menus.
5. Firefox and Safari; a phone (touch, the on-screen keyboard).
6. A browser without WebGPU: the message shows.
