# Qt Quick (QML) benchmark apps

The seven scenarios of `bench/SCENARIOS.md`, written in QML. They run
with the `qml6` runtime. There is nothing to build.

## Files

| file | what it is |
|---|---|
| `Bench.qml` | shared code: the window, the arguments, first-frame time, the frame loop and the output |
| `hello.qml` ... `app.qml` | one file per scenario. Each uses `Bench` as its root and handles `onStep(k)` |
| `bench.json` | how the harness runs these apps (see `bench/MANIFEST.md`) |
| `CMakeLists.txt`, `main.cpp` | optional: the same apps as one compiled program (see "Known limits") |

## How to run

Run the commands in `bench/qt`:

```sh
QT_FORCE_STDERR_LOGGING=1 /usr/bin/qml6 hello.qml -- script 300 1
QT_FORCE_STDERR_LOGGING=1 /usr/bin/qml6 cards.qml -- start 0 1
QT_FORCE_STDERR_LOGGING=1 /usr/bin/qml6 list.qml  -- idle 0 1 5
```

The arguments after `--` are `<mode> <frames> <vsync> [idle seconds]`.
QML cannot read environment variables, so the apps read their
arguments from `Qt.application.arguments`. When an argument is missing,
the app uses the default of `SCENARIOS.md` (mode `script`, the frame
count of the scenario, vsync `0`, idle 15 s). A frames value of `0`
also means "the default".

`QT_FORCE_STDERR_LOGGING=1` is necessary. Without it, Qt on this system
sends `console.log` to the systemd journal when stderr is not a
terminal, and the harness sees nothing. `bench.json` sets it.

Vsync off, as the harness does it:

```sh
QT_FORCE_STDERR_LOGGING=1 QSG_NO_VSYNC=1 vblank_mode=0 QT_QPA_PLATFORM=xcb \
  /usr/bin/qml6 cards.qml -- script 600 0
```

## Version and render backend

- Qt 6.12.0 (`qml6 --version` prints `Qml Runtime 6.12.0`), the system
  packages in `/usr/lib/qt6`.
- Render backend: the Qt RHI with **OpenGL** (OpenGL 4.6, Mesa 26.2,
  radeonsi). Qt picks OpenGL by default on Linux. It does not use
  Vulkan unless `QSG_RHI_BACKEND=vulkan` is set. Check with `QSG_INFO=1`.
- Render loop: `threaded` (Qt renders on its own thread).
- Window system: Wayland by default (`QT_QPA_PLATFORM=wayland;xcb`).
- Controls style: the default style of the runtime (Fusion on Linux),
  with the bench colors set in the palette.

## How the timing works

- `first_frame`: `Date.now()` in the first `frameSwapped` signal of the
  window.
- Modes: `start` quits right after `first_frame`. `idle` starts one
  single-shot timer and quits when it fires. `script` waits 500 ms, runs
  the steps, prints `frames` and `done`, and quits.
- Vsync on (`vsync` = 1): a `FrameAnimation` drives the script. Each
  tick applies one step. The interval is `frameTime` of the
  `FrameAnimation`, which has sub-millisecond detail.
- Vsync off (`vsync` = 0): the window signal `afterSynchronizing` drives
  the script. When the render thread has taken frame k-1, the app
  applies step k and asks for a new frame with `update()`. So the GUI
  thread works while the render thread draws, and there is one step per
  frame. The interval comes from `Date.now()`, which has only whole
  milliseconds (see "Known limits").
- The app also prints a line `bench wall_ms <ms> for <n> frames`. The
  harness ignores it. It is the total time of the script, so you can
  compute an exact mean.

## Vsync off: what works here

QML cannot set the swap interval. These are the results on this machine
(240 Hz display, so vsync gives 4.17 ms per frame; `hello`, 300
frames):

| environment | mean ms per frame | vsync really off? |
|---|---|---|
| none (Wayland) | 4.15 | no |
| `vblank_mode=0` (Wayland) | 4.15 | no |
| `QSG_NO_VSYNC=1` (Wayland) | 4.15 | no |
| `vblank_mode=0`, `QT_QPA_PLATFORM=xcb` | 1.14 | yes |
| `QSG_NO_VSYNC=1`, `QT_QPA_PLATFORM=xcb` | 1.14 | yes |

- On Wayland, nothing turns vsync off. Qt sets swap interval 0 when
  `QSG_NO_VSYNC=1` is set (QSG_INFO says so), but the frames still come
  at the display rate. The Wayland compositor paces them.
- Under X11 (here XWayland), Mesa honours `vblank_mode=0`, and Qt
  honours `QSG_NO_VSYNC=1`. Both work alone.
- So `env_vsync_off` in `bench.json` sets all three:
  `QSG_NO_VSYNC=1`, `vblank_mode=0` and `QT_QPA_PLATFORM=xcb`. This
  means that runs with vsync off use XWayland, and runs with vsync on
  use Wayland.
- `FrameAnimation` cannot measure frames faster than the display. When
  Qt sees that swaps do not wait ("broken vsync throttling"), it drives
  animations from a system timer at about the display rate. That is why
  vsync off uses `afterSynchronizing` instead.

## Size

`size` in `bench.json` counts only the QML files of one scenario:
`{scenario}.qml` and `Bench.qml` (a few kB). The Qt libraries are
shared system libraries in `/usr/lib` and `/usr/lib/qt6/qml`. A real
app would have to ship them (or depend on the system packages). The
harness also measures the mapped files of the running process, which
shows how much of Qt is loaded.

## How each scenario is made

- `hello`: a `Column` with two `Text` items and a `Button`.
- `list`: `ListView` with a delegate (`reuseItems: true`, as Qt
  recommends for long lists). The script sets `contentY`.
- `form`: 50 `TextField`s in a `Grid` (25 rows, top to bottom). The
  `onTextChanged` handler validates in JS, sets the error text and the
  border color, and updates a count of invalid fields. The `Submit`
  button is enabled when the count is 0. The script sets `text`, so the
  normal change handler runs.
- `dashboard`: `QtQuick.Shapes`: one `Shape` with a `ShapePath` and a
  `PathPolyline` per chart. Why not `Canvas`: `Canvas` paints on the
  CPU with QPainter into an image and uploads the image every frame.
  `Shape` makes GPU geometry, which is the normal GPU path of Qt Quick.
  The grid lines are 1 px `Rectangle`s.
- `editor`: a `TextArea` inside a `ScrollView`, monospace 13 px,
  `NoWrap`, plain text. The script calls
  `area.insert(area.cursorPosition, ch)`. The caret moves after the new
  character.
- `cards`: each card is an `Item` with a `RectangularShadow` (from
  `QtQuick.Effects`, Qt 6.9 and later), a `Rectangle` and a `Text`. The
  card moves by a `Translate` transform, so no layout runs.
  `RectangularShadow` draws the blurred rounded rectangle in one shader.
  It is the cheapest correct shadow Qt has. A `MultiEffect` shadow
  needs an offscreen layer and a blur pass for each of the 500 cards.
- `app`: `ApplicationWindow` with a `MenuBar` (6 menus), a `ToolBar`
  header with 24 `ToolButton`s, a `ToolBar` footer with 3 texts, and
  plain `Rectangle`, `Text`, `ScrollView`, `TabBar` and `TextField`
  items. All 300 tree rows and 100 property rows are real items
  (`Repeater`, not a `ListView`). The script changes the `selected`
  flag of only the old and the new row.

## Numbers seen while testing

Rough numbers from short runs on this machine (AMD Radeon 8060S,
240 Hz, Wayland). Vsync on: median `frames` value. Vsync off: total
time divided by frames.

| scenario | first_frame | vsync on, median | vsync off, mean |
|---|---|---|---|
| hello | 120-130 ms | 4.15 ms | 1.1 ms |
| list | 125-130 ms | 4.15 ms | 1.25 ms |
| form | 140-150 ms | 4.16 ms | 1.8 ms |
| dashboard | 115-140 ms | 4.15 ms | 1.6 ms |
| editor | about 5,000 ms | 45-50 ms | 45-47 ms |
| cards | 160-175 ms | 4.2-5.4 ms | 3.5 ms |
| app | 160-170 ms | 4.17 ms | 1.8 ms |

## Known limits

- **The editor is slow.** The first frame takes about 5 s, and each
  typed character takes about 45 ms. This is Qt's `TextArea` with a
  9 MB, 100,000-line document: Qt lays out the whole document at start,
  and an insert in the middle seems to rebuild the text nodes from the
  insert to the end. A `Flickable` with a bare `TextEdit` was even
  slower (more than 0.5 s per character), so the apps use `TextArea` in
  a `ScrollView`.
- **No ahead-of-time compilation.** The `qml6` runtime compiles the
  QML when it starts. It keeps the compiled code in a disk cache
  (`~/.cache`), so later runs load faster. With
  `QML_DISABLE_DISK_CACHE=1`, the start time here was the same within a
  few ms, because these files are small. A shipped Qt app compiles its
  QML with `qmlcachegen` (and to C++ with the QML script compiler). To
  measure that:

  ```sh
  cd bench/qt
  cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
  cmake --build build -j6
  QT_FORCE_STDERR_LOGGING=1 build/bench-qt hello -- script 300 1
  ```

  `CMakeLists.txt` uses `qt_add_qml_module`, and `main.cpp` loads
  `qrc:/qt/qml/Bench/<scenario>.qml`. In a test, the compiled program
  had the same first-frame times as `qml6`, within about 10 ms. To
  use it in the harness, change `run` in `bench.json` to
  `["build/bench-qt", "{scenario}", "--", "{mode}", "{frames}", "{vsync}"]`,
  `check` to `["build/bench-qt"]`, `build` to the two `cmake` commands,
  and `size` to `["build/bench-qt"]`.
- **Vsync off needs XWayland.** See "Vsync off: what works here".
- **Vsync off has whole-millisecond intervals.** QML has no
  high-resolution clock (`performance.now()` does not exist), and
  `FrameAnimation` cannot run faster than the display. So with vsync
  off, each `frames` value is a whole number of milliseconds, and the
  median is rounded. Use the `bench wall_ms` line for an exact mean.
- **Idle seconds.** The harness does not pass `BENCH_IDLE_S` as an
  argument, so `idle` mode quits after the default 15 s (the harness
  usually kills the app first). A 4th argument after `--` changes it.
- **The editor caret blinks** in `idle` mode, because the `TextArea`
  has focus. That is a Qt timer.
- **No `work` line.** Qt Quick does not give the CPU time per frame to
  QML.
- **Window size.** `ApplicationWindow` puts the menu bar, header and
  footer inside the 1280 x 800 window, so in `app` the content area is
  smaller than 800 px.
