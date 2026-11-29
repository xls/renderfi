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
  (`crates/renderfi/examples`), the `timeline` example of the modeler's
  timeline (`apps/modeler/crates/timeline`), `tree_bench` (`crates/rf-widgets/examples`) and the suite in `bench/`.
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
| 1. A piece for every subtree that is big enough, made at once | 0.341 → 0.431 ms (+26%) | 72.4 → 83.2 µs (+15%) | 30 → 37.5 µs (+25%) | too slow when all changes: a piece costs an allocation and a copy of its commands (a command is 200 bytes) |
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

Commit: "Kept pieces: a piece is made when a subtree is recorded a second time unchanged ...; start: no 5 ms clock measurement ..." (the start part).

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
| app shell (about 1,000 elements): process start to first frame | 34.8 ms | 32.2 ms |

Where the start of hello goes now (23.9 ms): the Vulkan driver 17 ms,
the window system 2.1 ms, the first frame 1.6 ms, the window 0.7 ms, all
of the UI (fonts, styles, markup, layout) 0.4 ms.

Where the memory of hello goes (39.3 MB resident, 19.4 MB proportional):
libLLVM 15.4 MB and the Radeon Vulkan driver 4.8 MB (both loaded by the
driver), system libraries about 6 MB, the program 5.7 MB, heap and other
private memory 5.1 MB. So about 11 MB is renderfi's and 26 MB is the
Vulkan driver stack. The 30 MB target cannot be met on this driver by
changes in renderfi; with the CPU renderer hello is 21 MB.

### 4. CPU renderer: 500 moving cards held 210 MB

Commit: "CPU renderer: 32 MB for text line images that are not shown any more".

The suspicion was the cache of shadow images. It is not: its key is the
size, the radius, the blur and the color, so 500 cards of one size share
one image. What grows is the cache of **text line images**
(`rf-render/src/fatmap_text.rs`): a run of glyphs is kept as an image
under a key that has its place in it, so text that moves in every frame
leaves one image per frame behind, and they were kept until 128 MB were
full. The peak follows the number of frames (87 MB after 50 frames, 208
MB after 200, 213 MB after 600), which is how it was found. The budget
is now 32 MB. The runs a frame draws always stay, so text that stands
still is not made again, whatever the budget.

`rf-bench-headless`, the build before against the build after, three
runs each in turns:

| Scenario | Peak resident memory | Work per frame, median | 95th percentile |
|---|---|---|---|
| cards (500 moving cards with text and shadows) | 213.5 → 65.6 MB | 0.551 → 0.555 ms | 0.812 → 0.883 ms |
| editor (100,000 lines) | 52.8 → 53.0 MB | 0.003 → 0.003 ms | 0.006 → 0.005 ms |
| list (10,000 rows, scrolled) | 79.8 → 80.1 MB | 0.206 → 0.213 ms | 0.332 → 0.328 ms |
| app shell | 28.3 → 26.5 MB | 0.065 → 0.062 ms | 0.072 → 0.073 ms |
| form, dashboard, hello | no change (26.6, 26.5, 14.5 MB) | no change | no change |

Next for this: a run that is new could be drawn from the glyph masks
without making an image (an image pays from the second frame on), which
would take the rest of the 65 MB and the work of making images for text
that moves.

### 5. rf-store: 100 000 records, a live query in a data grid (2026-11-28)

`cargo run --release -p rf-store --example store_bench` (AMD Ryzen AI Max+
395, release build). A collection of 100 000 orders with an index; a live
query (`open == true`, sorted by amount, about 50 000 rows) shown in a
data grid of 1000 x 700. Each frame, another thread changes some records
(one transaction through a `Writer`); the UI thread applies it
(`Store::apply`, which updates the live query), syncs the grid view and
updates the UI. 60 frames each.

| Step | Time |
|---|---|
| Insert 100 000 records (one transaction) | 47 ms (470 ns per record) |
| Build the live query (filter and sort) | 16.5 ms |
| The same query run once (what re-running a query per frame would cost) | 12.1 ms |

| Records changed per frame | `apply` (commit + live query) | `GridView::sync` | UI update | Whole frame (median) |
|---|---|---|---|---|
| 100 (0.1 %) | 0.024 ms | 0.000 ms | 0.000 ms | 0.018 ms |
| 1 000 (1 %) | 0.225 ms | 0.003 ms | 0.000 ms | 0.186 ms |
| 10 000 (10 %) | 6.4 ms | 0.12 ms | 0.003 ms | 5.6 ms |
| 1 (one commit on the UI thread, with the sync) | 0.002 ms | | | 0.001 ms |

A frame costs what changed: 10 times more records cost about 10 times
more (the 10 % row is a little worse: the changed records are no longer
in the cache). The grid view costs almost nothing, because the grid reads
only the rows in view, and a change of a row out of view is no paint at
all. Without live queries, the app would run the 12 ms query in every
frame that has a change.

### 6. Gestures, motion values and drag and drop (2026-11-29)

`cargo run --release -p renderfi --example gesture_bench`: a list of rows
in a scroll container; every row has `on-pan` (axis x) and is a drag
source, the list is a drop target. The median time of one frame (input,
update, display list), 200 frames each:

| Rows | Idle | Pointer moves | Pan (motion value) | The same with `transform` as text | Spring | Drag with its picture |
|---|---|---|---|---|---|---|
| 1 000 | 0.1 µs | 3.7 µs | 9.8 µs | 10.6 µs | 10.1 µs | 11.3 µs |
| 10 000 | 0.1 µs | 33.6 µs | 79.8 µs | 82.6 µs | 80.6 µs | 104.2 µs |

- With no gesture and no motion, the recognizers cost nothing per frame
  (a press walks up the tree once to make its arena).
- A pan does no hit test per move (it keeps the pointer like a capture):
  the first version did, and a pan of a list of 10 000 rows cost 109 µs.
- A motion value costs no style and no layout. Its frame costs about the
  same as a frame that sets `transform` from code, which restyles one
  node; the rest of both is the display list. That part grows with the
  number of children of the moved node's parent: the kept piece of the
  list is put together again, and it looks at each child (to cull it).
  Pointer moves without a button grow the same way (the hit test looks
  at the rows of the list). Both were there before this work.

## Tried, and what came of it

| What | Result |
|---|---|
| Kept pieces made at once for every big subtree | +10 to 26% in the display list part of frames where all changes; replaced by "a piece from the second record on" (section 1, versions 1 to 5) |
| Recording a piece straight into a list of its last size, to save the copy | about 5%; removed |
| Building the list in one piece when half of the nodes changed | no gain for scrolling, and the timeline's zoom lost its gain; reverted (it is done when more than twice as many marks as nodes came in) |
| Looking for hello's memory in renderfi | of 39 MB resident, 26 MB are the Vulkan driver and libLLVM; the trace rings (3 MB of address space) were never resident |

## What costs the most now (measured shares)

| Where | Share | Note |
|---|---|---|
| Start of hello, 23.9 ms | Vulkan driver 17 ms (71%) | the device could be made on a second thread while the window and the UI are made: about 6 ms less for an app shell |
| Start of the app shell, 32 ms | Vulkan 17 ms (53%), first update 3.1 ms (10%: layout 1.7, text 0.8, styles 0.6), first frame 2.5 ms, window system 3.1 ms, markup 1.0 ms, style index 0.8 ms (built twice: once per stylesheet) | |
| Timeline scrub, 167 µs | layout 83 µs (50%), display list 19 µs, the rest is the app's own work and the native widgets' painting | |
| Timeline zoom, 202 µs | layout 108 µs (53%) | |
| Terminal, all rows change (50 colors per row), 3.6 ms of UI work | layout 1.96 ms (54%: styles 0.85 of it), sync of the nodes 1.03 ms (29%), display list 0.46 ms (13%) | the CPU render of that frame is 5.7 ms |
| Tree view with template rows, wheel step, 218 µs | style and layout of the row nodes that come into view | |
| Live charts on the GPU, 0.92 ms per frame (`bench/`) | each of the 4 drawings is a new path of 200 points per frame; a path that is replaced is drawn into a sprite as big as its box on the CPU and uploaded, every frame | not done here. A stroked line of many points as short pieces (sprites that hug the line) or as line instances in the shader would cut it; the second needs new shaders for the three GPU backends |
| A display list command is 200 bytes (`size_of::<Cmd>()`; a paint is 64, a stroke style 32) | every pass over a list (GPU builder, damage, CPU renderer) reads it | `Cmd::Path` holds two paints and a stroke style inline and sets the size of every command; a box for them would make all commands much smaller. It changes the shape of a public enum that five crates match on, so it was left for a time when no other work is in those files |
