# The seven scenarios

This file is the contract. Every toolkit folder in `bench/` builds the same
seven apps from it. If a toolkit cannot do something exactly, do the
closest thing and write it in that folder's README under "Known limits".

Toolkits: renderfi, Electron, Flutter, Qt Quick (QML), Slint, egui.

## Common rules

- Window: **1280 x 800 logical pixels**, not resizable if the toolkit
  allows, title `bench <scenario>`.
- Look: background `#1d1f23`, text `#d8dbe0`, panels `#26282d`, lines
  `#3a3d44`, accent `#4a8cff`, error `#e5534b`. Base font: the toolkit's
  default sans serif at 13 px (no bundled fonts). Monospace where stated.
- GPU rendering on, in every toolkit (its default GPU path).
- No network, no files read at run time (data is made in code).
- Data comes from this hash, so every toolkit shows the same values:

  ```text
  hash(i) = (i * 2654435761) mod 2^32        (unsigned 32-bit)
  JS:     Math.imul(i, 2654435761) >>> 0
  Rust:   (i as u32).wrapping_mul(2654435761)
  Dart:   (i * 2654435761) & 0xFFFFFFFF
  QML:    use the JS form
  ```

## Environment variables (read by every app)

| name | values | default | meaning |
|---|---|---|---|
| `BENCH_MODE` | `start`, `idle`, `script` | `script` | what to do after the first frame (below) |
| `BENCH_FRAMES` | number | per scenario (below) | frames in the scripted interaction |
| `BENCH_VSYNC` | `0`, `1` | `0` | `0`: do not wait for the display between frames (throughput). Toolkits that cannot turn vsync off say so in their README |
| `BENCH_IDLE_S` | seconds | `15` | in `idle` mode, quit after this long (the harness usually kills the app first) |

Modes:

- `start`: show the window, print `first_frame` when the first frame is
  on screen (as close as the toolkit lets you know), then quit at once.
- `idle`: show the window, print `first_frame`, then do nothing at all
  (no timers, no animation) until `BENCH_IDLE_S` has passed, then quit.
- `script`: show the window, print `first_frame`, wait 500 ms, then run
  the scripted interaction for `BENCH_FRAMES` frames, print `frames`,
  `done`, and quit.

The script is driven from inside the app, by the toolkit's own frame
callback or timer: frame `k` (0-based) applies step `k`, then asks for
the next frame. **Never send input to the desktop.** Change the state
the way the app's own code would (set a value, call the handler).

## Output format (stdout, one line each, flushed)

```text
RFBENCH first_frame <epoch_ms>
RFBENCH frames <n> <ms> <ms> ...
RFBENCH work <n> <ms> <ms> ...
RFBENCH done
```

- `<epoch_ms>`: wall-clock time (Unix epoch, milliseconds, may have a
  fraction) right after the first frame was presented. The harness
  takes its own wall-clock time just before it starts the process, so
  the difference is start-to-first-frame.
- `frames`: the interval between consecutive presented frames during
  the script, in milliseconds, one value per frame after the first
  (n = frames - 1 or so). Measured with the toolkit's frame callback
  (requestAnimationFrame, FrameAnimation, frame callbacks, egui's frame
  loop, renderfi's present).
- `work` (optional): the CPU time the toolkit spent producing each frame
  on its UI thread(s), when the toolkit can tell (renderfi: update plus
  draw; Flutter: build plus raster from `FrameTiming`). Leave it out
  when the toolkit cannot tell.
- Anything else the app prints is ignored. Lines must start with
  `RFBENCH ` exactly.

## A. hello

- A column, padding 24, gap 12: a title `Hello, world` (24 px, bold), a
  button `Click me`, a label `Clicked 0 times`.
- Script (default 300 frames): frame `k` sets the label to
  `Clicked k times` (as the button's handler would).

## B. list (10,000 rows)

- A title `10,000 rows` above a scrolling list that fills the rest of
  the window. Use the toolkit's normal virtual list (Electron: a small
  hand-written virtual list or `content-visibility`; Flutter:
  `ListView.builder`; Qt: `ListView` with a delegate; Slint: `ListView`;
  egui: `ScrollArea::show_rows`; renderfi: `<repeat row-height>`).
- Row `i` (0-based), height **24 px**, four cells in a row: the number
  `i+1` padded to 5 digits (`00001`, width 60), `Item {i+1}` (width
  200), the value `(hash(i) % 100000) / 100` with two decimals (width
  100, right-aligned not required), and the status
  `["Open","Closed","Pending","Review"][hash(i) % 4]`. Odd rows have
  background `#26282d`.
- Script (default 600 frames): frame `k` sets the scroll offset to
  `k * 40` px (absolute, from code). 600 frames move 1,000 rows.

## C. form (50 fields with validation)

- A title `Form` and below it two columns of 25 rows each (fields 0 to
  24 left, 25 to 49 right). No scrolling: all fields are visible.
- Field `j`: a label `Field {j+1}` (width 90), a single-line text input
  (width 200, height 24), an error text (width 150, color error, empty
  when the field is valid). Below the columns a `Submit` button, enabled
  only when every field is valid.
- Rule `j % 5`:

  | rule | valid when | error text | initial value | invalid value |
  |---|---|---|---|---|
  | 0 | not empty | `Required` | `Alice` | `` (empty) |
  | 1 | has `@` with a `.` after it | `Invalid email` | `a@b.co` | `nope` |
  | 2 | an integer 0 to 120 | `0 to 120` | `42` | `500` |
  | 3 | at least 3 characters | `At least 3 characters` | `abcd` | `ab` |
  | 4 | at most 10 characters | `At most 10 characters` | `short` | `this is far too long` |

- An invalid input gets a border in the error color.
- Script (default 600 frames): frame `k` takes field `j = k % 50` and
  sets its text to the invalid value when `floor(k / 50)` is even, else
  to the initial value. Then it validates that field (error text,
  border) and updates the Submit button, as the input's change handler
  would.

## D. dashboard (live charts)

- A row of 4 tiles (label `Series {s+1}` and the latest value with one
  decimal, 24 px), and below them a 2 x 2 grid of line charts that fill
  the rest of the window, one per series.
- Series `s` (0 to 3), sample `n`:
  `v = 50 + 30 sin(0.05 n (s+1)) + 10 sin(0.31 n + s)` (radians).
- Each chart shows the last 200 samples as one polyline (width 2,
  accent color) on a panel background, y from 0 (bottom) to 100 (top),
  with 3 horizontal grid lines (at 25, 50, 75). No axes, no labels.
- At start the charts show samples 0 to 199. Script (default 600
  frames): frame `k` adds sample `200 + k` to every series (the oldest
  drops off), redraws the 4 charts and updates the 4 tiles.

## E. editor (100,000 lines, typing)

- A multi-line plain text editor that fills the window: monospace 13 px,
  no wrapping, no syntax colors, no line numbers. Use the toolkit's
  normal big-text widget (Electron: `<textarea>`; Flutter: `TextField`
  with `maxLines: null`; Qt: `TextArea` in a `ScrollView` or `TextEdit`;
  Slint: `TextEdit`; egui: `TextEdit::multiline` in a `ScrollArea`;
  renderfi: `code-editor` without a language and without line numbers).
- Text: 100,000 lines, line `i` (1-based) is
  `{i:06}  The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.`
  joined with `\n`.
- The caret starts at the beginning of line 50,000, which is scrolled
  into view.
- Script (default 600 frames): frame `k` types one character at the
  caret (the caret moves after it): `"hello world "[k % 12]`, except
  every 40th frame (`k % 40 == 39`) types `\n`. Use the most direct
  "insert at caret" call the toolkit has (in renderfi, text input to
  the focused editor through `Ui::input`).

## F. cards (500 moving cards with shadows)

- 500 cards, each 120 x 64 px, border radius 8, background
  `hsl((i * 37) % 360, 55%, 45%)`, a drop shadow (offset 0, 4; blur 12;
  `rgba(0,0,0,0.4)`), and a white label `Card {i}` (0-based).
- Card `i` at frame `k` (t = k / 60):
  - `x = (W-120)/2 + (W-120)/2 * sin(t * (0.5 + (i % 7) * 0.1) + i)`
  - `y = (H-64)/2 + (H-64)/2 * cos(t * (0.4 + (i % 5) * 0.1) + i * 1.3)`
  with W = 1280, H = 800. Move cards with a translation (transform)
  where the toolkit has one, so that no layout is needed.
- At start the cards are at their frame-0 places. Script (default 600
  frames): frame `k` moves every card to its place for frame `k`.

## G. app (start of a mid-size app)

An editor-like shell of about 700 to 1,000 UI elements:

- a menu bar with 6 items: File, Edit, View, Object, Window, Help;
- a toolbar with 24 buttons `T1` to `T24` (28 x 28);
- a left panel (width 260): a list of 300 tree rows, `Node {i}`, indent
  `(i % 4) * 16` px, height 22, in a scroll view, all rows real (not
  virtual);
- a center: a tab bar with 4 tabs (Scene, Graph, Script, Render) and a
  2 x 2 grid of view panels, each a dark box with a title `View {n}`;
- a right panel (width 300): 100 property rows, a label `Property {i}`
  and a text input with the value `{i * 1.5}` (one decimal), in a scroll
  view;
- a status bar with 3 texts: `Ready`, `300 nodes`, `100 properties`.

The main number is start-to-first-frame. Script (default 300 frames):
frame `k` selects tree row `k % 300` (accent background; the previous
row loses it) and sets the text of property `k % 100` to `{k}`.
