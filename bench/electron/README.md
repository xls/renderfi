# Electron

The Electron side of the benchmark suite. It builds the seven apps from
[../SCENARIOS.md](../SCENARIOS.md) with plain HTML, CSS and JavaScript.
There are no frameworks and no other dependencies.

## Versions

- Electron 45.5.0 (Chromium and Node.js as shipped with it), pinned in
  `package.json` and `package-lock.json`.
- Node.js 22.12 or newer and npm, only to install Electron.

## Files

- `main.js`: the main process. It reads the scenario from the command
  line (or `BENCH_SCENARIO`) and the `BENCH_*` variables, opens a
  1280 x 800 window with no menu, and prints the `RFBENCH` lines to
  stdout.
- `preload.js`: gives the page two calls, `rfbench.line()` and
  `rfbench.quit()`, over IPC. Context isolation and the sandbox are on.
- `src/bench.js`: shared by all pages. The modes, the first-frame time,
  and the scripted frame loop.
- `src/common.css`: the colors and the base font.
- `src/<scenario>.html`: one page per scenario.
- `bench.json`: tells the harness how to build and run (see
  [../MANIFEST.md](../MANIFEST.md)).

## Build

```sh
cd bench/electron
npm install
node node_modules/electron/install.js
```

Electron 45 does not download its binary during `npm install` any more.
The second command downloads it into `node_modules/electron/dist`.

## Run

```sh
cd bench/electron
BENCH_MODE=script BENCH_FRAMES=60 node_modules/electron/dist/electron . list
```

The last argument is the scenario: `hello`, `list`, `form`, `dashboard`,
`editor`, `cards` or `app`. The harness runs the same command.

## How it measures

- `first_frame`: when the page has loaded, the page calls
  `requestAnimationFrame` two times, one inside the other. In the second
  call it takes `performance.timeOrigin + performance.now()`.
- `frames`: the time stamps that `requestAnimationFrame` gives during the
  script. Frame `k` applies step `k` and then asks for the next frame.
- `work` is not printed. The page can time its own JavaScript, but not
  Chromium's style, layout, paint and raster work.

## Flags

- `BENCH_VSYNC=0` (the default): the main process adds the Chromium
  switches `disable-frame-rate-limit` and `disable-gpu-vsync` before the
  app is ready. GPU rendering stays on.
- `BENCH_VSYNC=1`: no switches. Frames follow the display.
- Always: `backgroundThrottling: false`, `spellcheck: false`, the
  application menu is removed.

## How each scenario is built

- hello: plain DOM. The step sets the label's `textContent`.
- list: a small hand-written virtual list. A tall spacer holds absolute
  rows, and only the visible rows (plus 4 above and below) exist. The
  step sets `scrollTop` and then fills the rows at once.
- form: `<input>` elements. The step sets `value` and calls the same
  function that the `input` event calls.
- dashboard: four `<canvas>` elements, drawn with the 2D context.
- editor: one `<textarea>` with `wrap="off"`. The step calls
  `document.execCommand('insertText')`. This is the path that real
  typing takes: it inserts at the caret and moves the caret.
- cards: 500 `<div>` elements with `box-shadow`. They move with
  `transform: translate(...)`. They have `will-change: transform`, so
  each card is its own GPU layer and no layout or repaint is needed.
- app: plain DOM, made from code with `innerHTML` at start. All 300 tree
  rows and 100 property rows are real elements.

## Known limits

- Electron has many processes (main, renderer, GPU, utility). The memory
  of one app is the sum of all of them, not only the first process.
- `first_frame` is the time of the renderer's second animation frame. It
  is not the time when the compositor showed the frame on the display.
  The real present can be a few milliseconds later.
- With vsync off, `requestAnimationFrame` can run much faster than the
  GPU shows frames (we saw 0.1 ms intervals in `hello`). Chromium then
  skips frames that are never shown. So, with vsync off, the small
  numbers are main-thread throughput, not frames on the display.
- editor: `setRangeText` was the first choice, but it replaces the whole
  9 MB value on each call. That took about 1,250 ms per frame, against
  about 65 ms with `execCommand('insertText')`. `execCommand` is
  deprecated in the web standards, but Chromium supports it and it is
  what typing does.
- editor: a 9 MB `<textarea>` is slow to load, so `first_frame` is about
  2 s.
- The window size is the content size (`useContentSize`). On a screen
  with a scale factor other than 1, the size in device pixels changes.
- The size of an app (`size` in `bench.json`) is the whole Electron
  folder (about 274 MB unpacked), plus the app files. A real app would
  pack the app files in an `asar` file, which changes little.
