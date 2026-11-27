# Performance log

Every change made for speed, memory or size is listed here with its
numbers. A change that did not pay is listed too, so nobody tries it
twice.

## How the numbers are made

- Release builds, on the development machine (AMD Ryzen AI Max, 32
  threads, Radeon 8060S, Linux, Wayland). The machine runs other builds at
  the same time, so a difference under 5% is noise unless it repeats.
- Old and new are run in turns (old, new, old, new, ...), five or seven
  rounds each, and the **median** of each number is taken.
- The programs are in the repository: the vterm `bench`
  (`apps/vterm/examples/bench.rs`), `style_bench` and `notes`
  (`crates/renderfi/examples`), the rf-timeline `timeline` example,
  `tree_bench` (`crates/rf-widgets/examples`) and the suite in `bench/`.
- When a change can be turned off at run time, the same program is run
  with it off and on. That is the fairest comparison: one binary, one
  layout of the code in memory.

## Switches for measuring

| Switch | What it does |
|---|---|
| `RF_PAINT_FLAT=1` | Builds every display list in one piece, with no kept pieces (the way before kept pieces). Also tells whether a wrong picture comes from a kept piece. |
| `RF_STARTUP_TRACE=1` | Prints where the time from the start of `main` to the first frame went (`rf_trace::startup`). |
| `RF_VULKAN_ALL_DRIVERS=1` | Loads every installed Vulkan driver, also the ones for GPUs that are not in the machine. |

## Results

### 1. Display list from kept pieces

Commits: "Display list from kept pieces" and the three after it.

Before, the display list was built in full whenever anything in it
changed (about 0.1 µs per node). Now the commands of a subtree are a list
of their own (a piece) that the list around refers to; a piece is used
again until something in its subtree changes (`crates/renderfi/src/kept.rs`,
DESIGN 2.5).

`RF_PAINT_FLAT=1` (before) against the default (after), same binary,
medians of five or seven runs in turns:

| Scenario | Part | Before | After |
|---|---|---|---|
| Terminal 200x60, 3201 nodes: typing (one row changes) | display list | 0.403 ms | 0.015 ms |
| | UI work of the frame | 0.457 ms | 0.071 ms |
| Timeline, 1592 nodes: hover over keys | display list | 44 µs | 4 µs |
| | whole step | 55 µs | 14 µs |
| Timeline: drag a key | display list | 66 µs | 4 µs |
| | whole step | 129 µs | 64 µs |
| Timeline: scrub the playhead | display list | 62 µs | 19 µs |
| | whole step | 216 µs | 167 µs |
| Timeline: pan (wheel) | display list | 66 µs | 39 µs |
| | whole step | 151 µs | 125 µs |
| Timeline: zoom (Ctrl+wheel) | display list | 67 µs | 38 µs |
| | whole step | 233 µs | 202 µs |
| Modeler, 826 nodes: hover move | update and list | 8.6 µs | 3.5 µs |
| Modeler: click (press and release, two frames) | update and list | 83.9 µs | 30.8 µs |
| Tree view, template rows, 1350 nodes: click on a plain box | whole step | 73 µs | 26.5 µs |
| Tree view, template rows: click to select | whole step | 155 µs | 112 µs |
| Tree view, template rows: click a checkbox in a row | whole step | 148 µs | 102 µs |

Frames where everything changes or moves must not pay for pieces they
never use. They do not (same runs; all within noise):

| Scenario | Part | Before | After |
|---|---|---|---|
| Terminal: all rows change, 50 colors per row | display list | 0.453 ms | 0.462 ms |
| Terminal: full plain lines, all rows change | display list | 0.077 ms | 0.082 ms |
| Tree view, template rows: fling frame | whole frame | 71.1 µs | 68.9 µs |
| Tree view, built-in rows: fling frame | whole frame | 23.4 µs | 23.8 µs |
| Tree view, template rows: wheel step | whole step | 215 µs | 218 µs |
| Timeline: zoom with 16 waveforms | display list | 32 µs | 32 µs |
| Textarea, 10,000 lines: typing in the middle | whole key | 0.022 ms | 0.023 ms |

How that was reached (each step measured the same way; the numbers are
the display list part, or the whole frame where said):

| Version | Terminal, all rows change | Tree view fling (whole frame) | Timeline, waveforms | Verdict |
|---|---|---|---|---|
| 1. A piece for every subtree that is big enough, made at once | 0.341 → 0.431 ms (+26%) | 72.4 → 83.2 µs (+15%) | 30 → 37.5 µs (+25%) | too slow when all changes: a piece costs an allocation and a copy of its commands (a command is about 200 bytes) |
| 2. As 1, and a piece that had a size before is recorded straight into a list of that size (no copy) | 0.496 → 0.566 ms (+14%) | not measured | 33 → 42 µs (+27%) | gave about 5%; dropped for 3 |
| 3. No piece for a node that changed for this list | 0.431 → 0.398 ms | 72.4 → 83.2 µs (+15%) | 31 → 39 µs (+26%) | fixed the terminal; scrolling still paid, because a scrolled node got a piece in every second list |
| 4. As 3, and nothing is kept when half of the nodes changed | 0.450 → 0.454 ms | 65.3 → 77.8 µs (+19%) | 31 → 40 µs (+29%) | no gain, and the timeline's zoom lost its gain (65 → 65 µs): reverted |
| 5. A piece is made when a subtree is recorded a second time unchanged; nothing is looked up or noted below a subtree that moves or below a scroll container that scrolled; one piece for the list when every node is styled again | 0.453 → 0.462 ms | 71.1 → 68.9 µs | 32 → 32 µs | kept |

What cost the time in versions 1 to 4 was found by timing the step that
drops pieces (0.2 µs in a fling frame: not it) and then by reading the
loop: every node with children got a second stack entry and every node a
weight check, about 10 ns per node, in frames that could keep nothing.

Correctness: `kept_tests.rs` gives a UI random changes of every kind that
can change the picture (tree, styles, text, hover, scrolling, the caret
and the selection, compositions, transforms, transitions and animations,
z-index, sticky and fixed nodes, native widgets that repaint, drawings and
pixels replaced from outside, the scale, tool overlays) and compares the
list of kept pieces with a list made from nothing, command for command,
after every step: 18,000 lists per run, half of them with pieces of very
small subtrees. Taking out one of the "this node changed" marks makes the
test fail within the first cases (tried with two of them). The older test
of incremental updates against full ones (`incremental_tests.rs`) compares
the lists too.

The test found one old fault that had nothing to do with pieces: when the
app made the text of the edited field shorter, the next key put the caret
back inside the text without asking for a new picture. Fixed in `edit.rs`.

### 2. Vulkan: drivers of absent GPUs are not loaded

Commit: "Kept pieces: no piece for a node that changed..." (the driver
part), `crates/rf-vulkan/src/drivers.rs`.

The Vulkan loader loads every installed driver to ask it for its GPUs.
On the development machine (one AMD GPU, the NVIDIA driver installed
too) that was most of the start: loading the NVIDIA driver takes about
150 ms. Now, on Linux on x86, the drivers of NVIDIA, AMD and Intel are
left out when no PCI device of that maker exists (the loader's
`VK_LOADER_DRIVERS_DISABLE`, set before the first instance unless the
user set a driver variable). The GPU that is picked is the same
(checked: "Vulkan on AMD Radeon 8060S Graphics (RADV STRIX_HALO)" both
ways). `RF_VULKAN_ALL_DRIVERS=1` (before) against the default (after),
`rf-bench-hello` and `rf-bench-app` with `BENCH_MODE=start`, seven runs
each in turns, wall clock from before the process starts to the first
frame:

| Scenario | Before | After |
|---|---|---|
| hello: process start to first frame | 192.7 ms | 30.1 ms |
| hello: `vulkan: load, instance, device` | 179.7 ms | 17.3 ms |
| app shell (about 1,000 elements): process start to first frame | 196.1 ms | 38.9 ms |

### 3. No 5 ms clock measurement at the start; fonts are not copied

Commit: "Start: no clock measurement...".

`RF_STARTUP_TRACE=1` showed 5.3 ms in "vulkan: shaders, layouts, pools".
It was not Vulkan: the GPU renderer makes two trace lanes, and making a
lane picked the trace clock, which sleeps 5 ms to measure the CPU's tick
rate. The clock is now picked when tracing is turned on, and
`rf_trace::now_ns` reads the system clock until then. The ring of a lane
(1.5 MB) is made with its first record.

The three bundled fonts (1.85 MB) were copied to the heap in every
`Ui::new`. They are now read where they are in the program
(`FontBytes::from_static`).

The build before against the build after, seven runs each in turns:

| Scenario | Before | After |
|---|---|---|
| hello: process start to first frame | 30.3 ms | 23.9 ms |
| hello: `vulkan: shaders, layouts, pools` | 5.23 ms | 0.16 ms |
| hello: fonts | 0.48 ms | 0.08 ms |
| hello: resident memory, idle (three runs each) | 40.4 MB | 39.3 MB |

Where the start of hello goes now (23.9 ms): the Vulkan driver 17 ms,
the window system 2.1 ms, the first frame 1.6 ms, the window 0.7 ms, all
of the UI (fonts, styles, markup, layout) 0.4 ms.

Where the memory of hello goes (39.3 MB resident, 19.4 MB proportional):
libLLVM 15.4 MB and the Radeon Vulkan driver 4.8 MB (both loaded by the
driver), system libraries about 6 MB, the program 5.7 MB, heap and other
private memory 5.1 MB. So about 11 MB is renderfi's and 26 MB is the
Vulkan driver stack. The 30 MB target cannot be met on this driver by
changes in renderfi; with the CPU renderer hello is 21 MB.
