# Benchmarks: renderfi against Electron, Flutter, Qt Quick, Slint and egui

This folder holds seven scenario apps, written once per toolkit, and a
harness that measures them from outside the process. The goal is a fair
comparison: the losses are published with the wins.

| folder | what |
|---|---|
| `SCENARIOS.md` | the contract: the seven scenarios, the environment variables, the output format |
| `MANIFEST.md` | `bench.json`: how the harness starts each toolkit |
| `run.py` | the harness (plain Python 3, no packages) |
| `compare.py` | compares two result files and lists regressions |
| `results/` | result files, `<date>-<machine>.md` |
| `renderfi/` | renderfi (a crate of the workspace: `rf-bench`) |
| `renderfi-only/` | the headless renderfi regression set (CI) |
| `electron/` | Electron (HTML, CSS, JS) |
| `flutter/` | Flutter desktop (Dart) |
| `qt/` | Qt Quick (QML, run with `qml6`) |
| `slint/` | Slint (`.slint` and a small Rust main; its own Cargo project) |
| `egui/` | egui with eframe and wgpu (its own Cargo project) |

The competitor folders are not part of the renderfi workspace and are not
built by `cargo test`. `bench/egui` and `bench/slint` are in the
workspace `exclude` list; they use crates.io, the renderfi workspace does
not. Each folder has a README with its build steps, versions and known
limits.

## The scenarios

1. **hello**: a title, a button, a label. Start time, memory floor, size, idle.
2. **list**: 10,000 rows in a virtual list, scrolled 40 px per frame.
3. **form**: 50 text fields with validation, one field changed per frame.
4. **dashboard**: 4 live line charts and 4 tiles, one new sample per frame.
5. **editor**: 100,000 lines of text, one character typed per frame in the middle.
6. **cards**: 500 cards with rounded corners and shadows, all moving every frame.
7. **app**: an editor-like shell of about 1,000 elements (menus, toolbar, tree, tabs, property panel). Start of a mid-size app.

Details, data and scripts: [SCENARIOS.md](SCENARIOS.md).

## Running

```sh
python3 bench/run.py --build --toolkit renderfi         # build and measure renderfi (dist profile)
python3 bench/run.py                                    # every toolkit that is built
python3 bench/run.py --toolkit renderfi qt --scenario hello cards
python3 bench/run.py --quick                            # a smoke test: fewer runs, not a result
python3 bench/compare.py bench/results/A.md bench/results/B.md
```

Each app opens a real window for a few seconds and closes it by itself.
The harness never sends input to the desktop: each app runs its scripted
interaction from its own timer or frame callback. Do not use the machine
while it runs (windows that cover the bench window change the numbers).

Build steps per toolkit (each folder's README has the details):

| toolkit | build | needs |
|---|---|---|
| renderfi | `cargo build --profile dist -p rf-bench` | this repository |
| Electron | `cd bench/electron && npm install` | Node.js; the Electron download stays in `node_modules` |
| Flutter | `cd bench/flutter && flutter create --platforms=linux . && flutter build linux --release` | Flutter SDK |
| Qt Quick | nothing (QML runs in `qml6`) | Qt 6 with Qt Quick, Controls, Shapes, Effects |
| Slint | `cd bench/slint && cargo build --release` | Rust, crates.io |
| egui | `cd bench/egui && cargo build --release` | Rust, crates.io |

`python3 bench/run.py --build` runs these build commands (from each
`bench.json`) before it measures.

## What is measured, and how

All numbers are taken from outside the app, from `/proc` on Linux, except
the frame times, which only the app can see.

- **Start to first frame (cold and warm).** The harness takes the wall
  clock just before it starts the process. The app prints the wall clock
  right after its first frame is presented (`RFBENCH first_frame`). The
  difference is the start time. *Warm*: the app's files are in the page
  cache (after warm-up runs). *Cold*: before each run the harness drops
  every file the app mapped (its binary and libraries, found in
  `/proc/<pid>/maps`) from the page cache with
  `posix_fadvise(DONTNEED)`. This needs no root, but pages that other
  running programs share (the C library, the GPU driver) stay cached, so
  it is "cold app files", not a cold machine. A truly cold start needs a
  reboot or `echo 3 > /proc/sys/vm/drop_caches` as root.
- **Memory.** One second after the first frame: RSS and PSS summed over
  the app and all its child processes (`/proc/<pid>/smaps_rollup`).
  PSS divides shared pages between the processes that share them, so it
  is the fairer number for multi-process apps like Electron. *Peak RSS*:
  the largest sum seen while the script runs (sampled every 50 ms).
- **Idle.** After the first frame and one second to settle, 10 seconds
  without input: CPU time (`utime + stime` from `/proc/<pid>/stat`, all
  processes) and context switches per second (`voluntary_ctxt_switches`
  plus `nonvoluntary_ctxt_switches` of every thread). `perf` is not
  installed here, so context switches stand in for wake-ups; they count
  each time a thread sleeps or is preempted, which is close.
- **Frame times.** Each app logs the interval between its presented
  frames during the script (`RFBENCH frames`) and, where the toolkit can
  tell, the CPU work per frame (`RFBENCH work`). The harness reports the
  median, 95th and 99th percentile of the median run of 3. With vsync off
  (the default) the interval is the throughput: how fast the toolkit can
  make frames. With `--vsync` it shows pacing at the display rate.
- **Size.** *Ship MB*: the files a user must download for this one app
  (the binary; for Electron the Electron runtime folder plus the app; for
  Flutter the bundle folder; for Qt the QML files only, because Qt is a
  system library here). *Mapped MB*: all files the running app maps,
  libraries included (the system's Qt, Mesa and Vulkan drivers too), so
  apps that lean on system libraries are visible.

### Click-to-pixel latency (not automated)

The time from a physical click or key press to the changed pixel needs
hardware or a screen recorder; nothing in software inside the machine
sees the photons. The method:

1. A camera at 240 fps or more (a phone in slow motion works), or a
   photodiode on the screen with a microcontroller that acts as a USB
   mouse or keyboard and times the change (the "button to photon" rig).
2. Typing: [Typometer](https://github.com/pavelfatin/typometer) types
   into the window and watches the screen; it works with any toolkit.
3. Use the **editor** scenario with `BENCH_MODE=idle` (the window stays
   open and does nothing until input comes), at 60 Hz and at the
   display's highest rate. Report the median and the 95th percentile of
   at least 50 presses.

The hooks: every app has an `idle` mode that waits for real input, and
renderfi apps answer the inspection protocol (`rf-inspect`) in debug
builds, so a tool can find where to click. Synthetic input sent by the
harness would skip the OS input path, so the harness does not do it.

### Windows and macOS

The scenario apps run on Windows and macOS (renderfi uses Direct3D 12 and
Metal there). `run.py` reads `/proc`, so it is Linux only for now. The
plan for the other systems:

- Windows: memory as the private working set and peak working set
  (`GetProcessMemoryInfo`, or PowerShell `Get-Process`), CPU from
  `GetProcessTimes`, wake-ups from ETW (`xperf` or Windows Performance
  Recorder), frame times also from PresentMon. Cold start: `RAMMap`
  ("Empty Standby List").
- macOS: memory as the "footprint" (`footprint <pid>` or
  `vmmap --summary`), CPU and wake-ups from `top -stats
  pid,cpu,idlew` or `powermetrics`, frame times also from Instruments.
  Cold start: `sudo purge`.

## Fairness rules

1. **Release builds** with each vendor's recommended flags, written in
   each folder's README. renderfi uses the `dist` profile (fat LTO, one
   codegen unit, stripped); egui and Slint use the same settings.
   Electron runs from its stock runtime. Flutter uses `--release`
   (AOT). Qt runs QML in the stock `qml6` runtime (see its known limits).
2. **The same window size and scale**: 1280 x 800 logical pixels, at the
   display's scale factor, for every toolkit.
3. **Vsync off where throughput is measured** (the default). Toolkits
   that cannot turn it off are marked in the tables and in their README;
   their frame times are then pacing, not throughput. `--vsync` measures
   pacing for all.
4. **GPU on for all**: each toolkit's default GPU path (renderfi:
   Vulkan; Electron: Chromium's GPU process; Flutter: its default
   desktop renderer; Qt: the RHI default, OpenGL on Linux; Slint: its
   Skia renderer on OpenGL; egui: wgpu on Vulkan).
5. **Warm-up runs** before each measurement (2 by default), not counted.
6. **The median of N**: 5 starts per start time, 3 scripted runs (the
   median run is reported). Use `--runs` for more.
7. **The same hardware**, one machine per result file, nothing else
   running, on mains power. The result file records the machine.
8. **The versions are recorded** in each result file (the toolkit, the
   kernel, the session).
9. **The same work**: the same data (from one hash), the same number of
   elements, the same script, the normal widget of each toolkit (its
   virtual list, its text field). Where a toolkit cannot do the same
   thing, its README says so. Fonts are each toolkit's default sans
   serif; renderfi bundles its fonts, the others use the system's.
10. **Publish the losses.** A result file is committed as it came out.

## Known limits

These matter when reading the tables. Each toolkit's README has more.

- **All**: `first_frame` is the moment the app *thinks* its first frame
  was presented (after its present call or its frame callback). The
  compositor shows it a little later, the same for all toolkits. The
  exact time on screen needs the compositor's presentation feedback or a
  camera.
- **All**: context switches are a stand-in for wake-ups.
- **All, vsync off**: the frame interval is how fast the app hands frames
  to the GPU and the compositor. With a present mode that does not wait
  (mailbox), the compositor shows only some of them. It is a throughput
  number, not frames on screen.
- **All, vsync off on Wayland**: Qt Quick and egui cannot run faster than
  the display on native Wayland (the compositor's frame callback paces
  them). For the scripted runs with vsync off the harness starts them
  under XWayland (`env_vsync_off` in their `bench.json`). Start, memory
  and idle runs stay on native Wayland for every toolkit.
- **renderfi**: the window apps use `rf-app` (GPU renderer, input, the
  screen reader bridge), not the developer tools. The editor scenario
  uses `code-editor`, renderfi's big-text widget, without a language and
  without line numbers; the others use their plain text widgets. A focused
  editor blinks its caret in every toolkit, so the editor's idle numbers
  are not zero anywhere. `BENCH_DEBUG=1` prints the time of each start
  stage (window, renderer, UI, first draw) to stderr. `BENCH_PARTS=1`
  prints where the time of the scripted frames went (the step, the
  update, the draw and of it the GPU build, record and submit) and what
  each frame uploaded (atlas and buffer bytes, sprites drawn, the share
  of the window drawn again), as medians.
- **renderfi and egui (Vulkan)**: creating a Vulkan instance loads every
  installed Vulkan driver. A machine with the NVIDIA driver installed but
  no NVIDIA GPU pays about 150 ms for it at every start (see the result
  file). `--env VK_DRIVER_FILES=... --tag ...` measures without it.
- **Electron**: several processes (browser, GPU, renderer, utility); the
  memory is the sum. `first_frame` is the renderer's second
  `requestAnimationFrame`, not the GPU process's present. The editor
  types with `document.execCommand('insertText')` (the browser's own
  typing path); `setRangeText` copies the whole 9 MB value per key.
- **Flutter**: cannot turn vsync off on desktop: its frame intervals are
  pacing, its `work` (build plus raster time from `FrameTiming`) is the
  throughput number. Not installed on the machine of the first result.
- **Qt Quick**: runs in the stock `qml6` runtime on OpenGL. Its README
  has a compiled build (CMake, `qt_add_qml_module`); it started within
  about 10 ms of `qml6` here, because `qml6` caches compiled QML on disk.
  Vsync-off intervals come from `Date.now()`, whole milliseconds.
- **Slint**: no public way to turn vsync off: its frame intervals are
  pacing. Skia on OpenGL (the wgpu Skia renderer drew nothing here). The
  editor lays out the whole text per key (about 2 s), so its script has
  20 frames (`frames` in its `bench.json`).
- **egui**: immediate mode: it lays out the whole visible UI every frame
  by design, and `first_frame` is the start of its second frame. Its
  editor lays out all 100,000 lines per key.
- **Cold start** is "cold app files", not a cold machine (see above).

## renderfi's own regressions: `renderfi-only`

`bench/renderfi-only` runs the same seven scenarios without a window, on
the CPU renderer (fatmap), in one process each, in well under a minute:

```sh
sh bench/renderfi-only/run.sh                     # build, run, write bench/results/<date>-<machine>-renderfi-only.md
python3 bench/compare.py OLD.md NEW.md            # exit code 1 on a regression over 10 %
target/release/rf-bench-headless list             # one scenario, RFBENCH lines only
```

Here `frames` is the time of each scripted step (the step, the update,
and drawing the changed pixels on the CPU) and `work` the same without
the drawing; `startup` is the time inside the process from `main` to the
first frame. It is not part of `cargo test`. In CI, run it on a quiet
machine, keep the result file of the main branch as an artifact, and
fail the job when `compare.py` exits with 1:

```sh
sh bench/renderfi-only/run.sh --out new.md
python3 bench/compare.py baseline.md new.md --toolkit renderfi-headless --threshold 10
```

Shared CI runners are noisy: use a threshold of 15 to 20 % there, or a
dedicated machine.
