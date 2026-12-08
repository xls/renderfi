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
  (`apps/vterm/examples/vterm_bench.rs`), `style_bench` and `notes`
  (`crates/renderfi/examples`), the `timeline` example of the modeler's
  timeline (`apps/modeler/crates/timeline`), `tree_bench` (`crates/rf-widgets/examples`) and the suite in `bench/`.
- Memory is counted, not timed: `memory_pages` and `interact_bench --
  memory` (`crates/renderfi/examples`) run with an allocator that counts
  the live bytes and the allocations. Section 11 has the numbers.
- When a change can be turned off at run time, the same program is run
  with it off and on. That is the fairest comparison: one binary, one
  layout of the code in memory.

## Switches for measuring

| Switch | What it does |
|---|---|
| `RF_GPU_RETAIN=0` | The GPU renderers keep nothing from frame to frame: every frame is built, written and drawn in full (the way before section 6). Also tells whether a wrong picture comes from something kept. |
| `RF_GPU_LINES=0` | The GPU renderers draw strokes of one color into the atlas, as before section "Live charts" (and not as line pieces). |
| `RF_LAYOUT_CHECKS=0` | The layout does not end a change at the first node that keeps its size: it lays out every node above a change up to a box of a set size (the way before section 7). The layout is the same. |
| `RF_PAINT_CULL=0` | Leaves nothing out of a display list for the clip around it: every node that is shown is in the list, in view or not. Also tells whether a wrong picture comes from a node that was left out. |
| `RF_PAINT_FLAT=1` | Builds every display list in one piece, with no kept pieces (the way before kept pieces). Also tells whether a wrong picture comes from a kept piece. |
| `RF_PAINT_RUNS=0` | No runs of children as kept pieces (the way before section 8). |
| `RF_PAINT_MOVES=0` | A run that only moved by whole pixels is recorded again, not used again at an offset (the way before section 8, "exact scroll reuse"). |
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

### 6. GPU frames follow the change (2026-11-29)

Commits: "GPU work follows the change" and the three after it.

Before, every GPU frame was made in full. The builder walked the whole
display list, at about 50 ns per instance. All instances and clip entries
were written to the GPU's buffers. Every batch was a draw call. Every
pixel of the window was shaded again. So a hover in a full window cost
what the whole window costs. DESIGN 4.4 has what is done now:

- The builder keeps the instances of the kept pieces of the display list.
  It copies them, or leaves them where they are.
- A frame writes only the changed bytes to the buffers of its slot.
- The Vulkan backend keeps the picture of each window image. It draws
  only the damage and tells the window system the damage.
- A node with many children keeps the ink bounds of its children in
  groups. A long list is culled and hit-tested one group at a time.
- A child that is out of view is not put on the display list's stack.

The bench is `paint_bench`:
`cargo run --release -p rf-vulkan --example paint_bench`.
The window is 1600 x 1000 pixels. It has a list of 10,000 rows in a
scroll container. It has a panel of 2,400 cells with text, gradients and
shadows. It has a spinner. That is 34,809 nodes. Drawn in full, it is
3,786 instances and 1,393 draw calls. The frames are drawn offscreen with
Vulkan, as a window frame is drawn. The bench waits for the GPU after
each frame.

Times are in microseconds, medians of 400 frames. "Before" is the build
before these commits. `RF_GPU_RETAIN=0` gives the same numbers for the
builder, the record and the GPU columns.

| Case | | input and update | display list | GPU builder | record | wait for the GPU | whole frame |
|---|---|---|---|---|---|---|---|
| hover from row to row | before | 32 | 73 | 185 | 283 | 712 | 1,300 |
| | after | 5 | 9 | 26 | 2 | 34 to 70 | 85 to 128 |
| a color transition on one button | before | 3 | 3 | 183 | 282 | 710 | 1,192 |
| | after | 3 | 3 | 4 | 4 | 21 | 44 |
| the long list scrolls | before | 56 | 72 | 183 | 279 | 714 | 1,321 |
| | after | 5 | 9 | 80 | 7 | 80 | 200 |
| a spinner turns next to the heavy panel | before | 2 | 3 | 186 | 292 | 733 | 1,228 |
| | after | 2 | 2 | 4 | 4 | 22 | 42 |
| a frame with no change, drawn again | before | 0 | 0 | 203 | 300 | 721 | 1,240 |
| | after | 0 | 0 | 4 | 0 | 18 | 31 |

What a frame gives the GPU:

| Case | Bytes written to buffers | Draw calls | Pixels drawn again |
|---|---|---|---|
| any frame, before | 271,200 | 1,393 | 100% |
| hover | 1,200 | 4 | 1.0% |
| color transition | 48 | 1 | 0.1% |
| scroll | 270,896 | 30 | 19.4% (the list's box) |
| spinner | 128 | 1 | 0.2% |

The scroll writes nearly all bytes. A row that comes into view adds
instances, and every instance after it gets another index.

The column "wait for the GPU" is the time from the submit until the GPU
is done. It includes the wake-up of the waiting thread. For a small frame
it has two usual values, about 20 and about 70 microseconds. A window
frame does not wait.

`interact_bench` is a form in an app shell: 1,206 nodes and about 600
instances. These are the times of the GPU builder alone, with no GPU.

| Interaction | GPU builder before | after |
|---|---|---|
| one typed character | 21.9 µs | 8.7 µs |
| slider drag | 22.8 µs | 5.6 µs |
| one element turns | 25.4 µs | 8.8 µs |
| hover from row to row | 18.9 µs | 20.5 µs |
| a frame with no change (the list is one piece) | 18.7 µs | 22.0 µs |

In the last two rows nothing can be kept. The rows under the pointer are
small, so they are not pieces of their own. A piece is a subtree of 12
commands or more (section 1). A list that never changed is one piece. So
these rows show the cost of the comparison with the frame before. It is
about 3 ns per instance. It was 15 ns before instances at their old place
were compared as bytes. The upload and the pixels of such a frame still
follow the change.

Frames of the modeler's size gain less CPU time than the bench. Their
builder time was small already: about 50 µs for 1,446 instances. They
gain the upload and the pixels.

Two budget tests keep this:

- `renderfi/tests/hover_budget.rs`: the limits of a hover frame are 4
  nodes styled, 700 instances made again, 6 KB changed, 3% of the window
  drawn again and 400 µs. It measures 2 nodes, 474 instances, 2.7 KB,
  1.4% and 34 µs.
- `a_hover_frame_draws_and_writes_little` in
  `rf-render/tests/gpu/retain.rs`, on the GPU: the limits are 6% of the
  picture drawn again, 8 KB written and 12 draw calls. It measures 3.9%,
  3.7 KB and 5 draw calls.

Correctness: see DESIGN 4.4, "Exact by test". The window path was checked
on Wayland with RADV by `retain_window`. It read 150 window images back.
All were equal to the frames drawn in full. The validation layer gave no
message.

Memory: the builder fills two lists in turns, so it holds the instances
and clip entries of the last two frames. It also holds the bytes of the
pieces, 48 MB at most. Past that all are dropped. For the bench these are
0.6 MB and 1.2 MB. Kept layer pictures have a budget of their own:
`BuilderOptions::layer_budget`, 256 MB by default. A new picture takes
the room of the ones shown least recently. The kept bytes never go over
the budget. The test is
`kept_layers_stay_inside_the_budget_and_the_least_recently_shown_go_first`.

Not done, and why:

- Direct3D 12, Metal and WebGPU keep the instances, because that is the
  shared builder. They still write and draw every frame in full. The
  three device calls are written for Vulkan only. The next step there is
  DXGI `Present1` with dirty rectangles, and a Metal layer that keeps its
  drawables. Both need a machine to test on.
- A frame with an effect layer, a backdrop or a 3D transform is drawn in
  full. The damage is not followed through pool textures.
- No region has a texture of its own. See "Tried" below and DESIGN 4.4.
- The paint-only path of the update was there already (2.5.1). A step of
  a transition or an animation matches no selector and lays out nothing.
  A hover matches only the nodes that a `:hover` rule can reach. That
  takes 2 to 3 µs in the table above, so nothing was added to it.
### 7. Gestures, motion values and drag and drop (2026-11-29)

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

### 7. Layout and text follow the change (2026-11-29)

Commits: "Layout: a change ends at the first node that keeps its size",
"Text is shaped once", "CSS contain, content-visibility and
contain-intrinsic-size".

Before, a change was laid out up to the next box of a set size. Most
boxes are no such box: a row has the height of its label, and a list asks
each row for its smallest height. So one new label in a list of 1,000
rows laid out the list. Text was shaped again for every new width.
DESIGN 2.5.1 and 5 have what is done now:

- A node above a change is checked: the sizes it gave are worked out
  again and compared. The change ends at the first node that keeps them.
- Text is shaped once. A new width breaks the lines of the shaped text, a
  line aligned in another width is moved, a line cut with "…" is kept.
- `contain` and `content-visibility: auto` are there for what the author
  knows and the engine cannot see.

The bench is `list_bench`:
`cargo run --release -p renderfi --example list_bench`. It has a list of
1,000 rows in an app shell with a header: 4,007 nodes. A row has an icon,
a label that grows and a number of fixed width. Each frame changes text
and nothing else. Times are in microseconds: the median of 400 frames,
and of five runs of the old and the new build in turns. "Before" is the
build before these commits. `RF_LAYOUT_CHECKS=0` gives the numbers of
"before" for the layout part.

| Case | Update before | Update after | Laid out after | Shaped after | Display list |
|---|---|---|---|---|---|
| the frame counter in the header (a fixed width, next to a tagline that is cut) | 5.0 | 3.1 | 1 | 1 | 1.1 |
| the label of one row | 139 | 3.2 | 1 | 1 | 12 |
| the number of one row (a text of fixed width) | 148 | 2.2 | 1 | 1 | 12 |
| the labels of the 30 rows in view | 242 | 75 | 30 | 30 | 18 |
| the labels of all 1,000 rows | 3,503 | 2,582 | 1,020 | 1,000 | 123 |
| the 30 labels in view, between two texts that were shown before | 191 | 29 | 30 | 0 | 19 |
| the label of one row, in a list whose rows have no set height | 191 | 3.4 | 1 | 1 | 12 |

What the table says:

- One changed label costs 3 µs of update, whatever the list is. Most of
  it is shaping the new text (about 1.9 µs for 28 characters).
- 30 labels cost 30 times one label. With text that was shown before
  (the cache has it), each one costs 1 µs.
- When every row changes, the list is laid out as before. The gain there
  (26%) is the text: each label was shaped twice before (measured, then
  laid out in its box), and once now.
- The display list is now the larger part of such a frame: 12 µs for one
  label in a list of 1,000 rows. It is not part of this work.

The app in `apps/showcase`
(`cargo run --release -p showcase --example label_bench`): the frame
rate label gets a new text in every frame.

| Window | Update before | Update after | Display list |
|---|---|---|---|
| 700 x 450 (the tagline is cut) | 8.2 | 5.7 | 3.3 |
| 1600 x 1000 | 8.0 | 5.7 | 3.5 |

The update there is the app's frame, the data binding of the label, the
styles, the layout and the text. The label is laid out alone (1 node),
and the tagline keeps its cut line.

`interact_bench` (a form in an app shell), the update part of a frame:

| Interaction | 1,206 nodes before | after | 11,636 nodes before | after |
|---|---|---|---|---|
| one typed character | 6.7 | 5.5 | 6.9 | 5.2 |
| slider drag | 3.8 | 3.9 | 3.9 | 4.1 |
| one element turns | 2.5 | 2.5 | 2.4 | 2.3 |
| hover from row to row | 2.6 | 2.7 | 2.7 | 2.7 |
| window 1 pixel wider | 496 | 428 | 7,887 | 7,027 |

These frames were cheap before: the rows of that form have a set height,
so they were boundaries already. A resize lays out every node, as it
must. It gains what the text gains.

`load_bench` (the first update of a view, warm) and `tree_bench`:

| Case | Before | After |
|---|---|---|
| form from markup, first update | 3.41 ms | 3.51 ms |
| form from code, first update | 3.89 ms | 3.78 ms |
| 500 cards, first update | 12.5 ms | 10.9 ms |
| tree view, scroll step | 54 µs | 55 µs |
| tree view with row templates, scroll step | 149 µs | 153 µs |

All but the cards are inside the noise of the machine. The rows of the
tree view are placed by a native widget, with layouts of their own that
this work does not reach.

`content-visibility: auto` (`list_bench skip`): a list of 10,000 rows,
40,007 nodes.

| | Plain rows | Rows with `content-visibility: auto; contain-intrinsic-size: auto 24px` |
|---|---|---|
| first update | 72 ms | 15 ms |
| first display list | 1.7 ms | 0.4 ms |
| a frame that scrolls by 40 pixels (update) | 0.1 µs | 57 µs: 2 rows show, 2 are skipped, 6 nodes laid out |
| a label changes in a row out of view | 4.1 µs, 1 text shaped | 4.0 µs, none shaped |

So it pays where the rows are many and the first frame matters. It costs
a little in every scroll step, because rows are laid out as they come
into view. The first update with it is the styles of all nodes: they are
not skipped.

Memory: text that wraps keeps its shaped form next to its layouts. That
is about as many bytes again as one layout of it. In `load_bench` the
text cache of the form grew from 1,264 KB (1,300 entries) to 1,818 KB
(1,916 entries). The memory of that view grew from 3.7 to 4.3 MB, and
the memory of 500 cards from 14.7 to 16.2 MB. The cache keeps to its
budget (16 MB), and `Ui::text_stats` counts what it holds and drops.

Correctness: the random tests compare every number with a layout or a
text layout made from nothing.

- `rf-layout`: `random_edits_match_a_full_layout`, 14 seeds of 3,000 to
  4,000 cases each.
- `rf-text` `tests/shaped.rs` and `renderfi` `cache_tests`: 6 seeds of
  4,000 cases each.
- `renderfi`: `contain_matches_a_full_update`, and the tests of whole
  UIs (`incremental_tests`, `kept_tests`, `glide_tests`).

For three rules of DESIGN 2.5.1 the rule was taken out, to see the test
fail that it is there for: columns, the shape of a node, fixed nodes
under `contain`. No golden changed.

Not done, and why:

- The layouts that a native widget makes for its children (tree view,
  data grid, dock) and the boxes in a text use caches of their own, which
  are made new in each update. A change there is laid out as before.
- A node measured in more than four ways (a window that was resized many
  times) is not checked until its results are dropped once.
- The widest word of a text (its min-content width) is still measured
  with a layout of its own. Taking it from the shaped text gives other
  bits in the last place.
- An item of shaped text is 32 bytes. A text offset of 4 bytes makes it
  24 bytes: that changes the type of a field that the whole layout code
  reads, so it was left.

### Live charts: line pieces on the GPU (2026-11-30)

The dashboard of `bench/` (4 live line charts of 200 points and 4 tiles,
one new sample per frame) took 0.92 to 0.95 ms a frame on the GPU; egui
takes 0.17 ms. `BENCH_PARTS=1` (new: the window bench prints where the
time of each scripted frame goes) showed why:

| Part (µs, median) | Before | After |
|---|---|---|
| the app's step (4 new drawings) | 22.6 | 17.8 |
| update (styles, layout) | 14.1 | 8.8 |
| draw, all of it | 928 | 71 |
| of it: GPU build | 869 | 47 |
| of it: record (with the atlas upload) | 30 | 4 |
| of it: submit | 14 | 9 |
| atlas bytes uploaded per frame | 1,001,720 | 0 |
| sprites drawn by fatmap per frame | 16 | 0 |

Before, each frame drew the 4 lines and the 12 grid lines with fatmap
into sprites as big as their boxes and uploaded 1 MB of atlas.

What changed:

1. **Line pieces** (`rf-render/src/lines.rs`, `gpu/line.rs`, `KIND_LINE`
   in `shaders/ui.frag`): the stroke of a volatile path in one color is
   cut into straight pieces (curves too, 0.05 px from the curve), one
   instance each, drawn by the effects shader from the distance of the
   pixel to the stroke, with round, miter and bevel joins and butt,
   round and square caps. No sprite, no atlas. Each pixel is drawn by one
   piece only, so a translucent line is not darker where pieces meet.
   `lines::coverage` is the same math on the CPU: the GPU must match it
   (tests/gpu/lines.rs, at 1, 1.25 and 1.5).
2. **The grid stays**: `set_drawing` keeps the path of the drawing before
   where the points are the same (`canvas::Prepared::replacing`), so the
   grid lines are the same paths in every frame: cached sprites, drawn
   once.
3. Damage: `add_rects` joins the boxes of instances that follow each other
   before it searches the list (27 instead of 35 µs for 800 changed pieces).

A path that stays (an SVG icon) is still drawn once into the atlas: one
instance in the batch of the other sprites is cheaper than a batch of
line pieces with the larger shader (the modeler would need many more
draw calls). `RF_GPU_LINES=0` turns the pieces off.

The bench (vsync off, 5 scripted runs, frame p50 / p95 in ms; one binary,
`RF_GPU_LINES=0` for "off"):

| Scenario | renderfi off | renderfi on | egui |
|---|---|---|---|
| dashboard | 0.89 / 0.91 | 0.10 / 0.15 | 0.17 / 0.21 |
| hello | 0.03 / 0.06 | 0.03 / 0.07 | 0.13 / 0.18 |
| list | 0.19 / 0.21 | 0.19 / 0.21 | 0.27 / 0.30 |
| form | 0.07 / 0.12 | 0.06 / 0.10 | 0.36 / 0.42 |
| editor | 0.24 / 0.30 | 0.24 / 0.30 | 37.7 / 46.4 |
| cards | 0.96 / 0.98 | 0.99 / 1.01 | 1.37 / 1.60 |
| app | 0.07 / 0.11 | 0.07 / 0.10 | 0.70 / 0.73 |

The other scenarios draw no volatile strokes: they are the same within
the noise. renderfi's "work" is the whole frame (the step, the update,
the display list, the GPU build, the record and the submit): 0.10 ms.
egui's "work" (0.02 ms) is only its UI pass, without the tessellation and
the drawing, so the two are not the same measure.

The damage of a dashboard frame is the 4 plot areas and the 4 changed
values; together that is more than 60% of the window, so the whole
window is drawn (`FULL_SHARE`). A chart in a larger UI draws only its
plot area (`a_new_sample_damages_only_the_chart`).

Not done, and why:

- A ring buffer of points that the GPU keeps, with a transform that
  scrolls the plot: a frame would upload one piece instead of 200 (40 KB
  of instances now). But every pixel of the plot changes when the line
  moves, so the damage stays the plot, and the build of 800 pieces is
  47 µs. The frame is already under egui's.
- Line pieces inside a transform that turns or animates, dashes, and
  gradients along the line: those strokes go to the atlas as before.
- A translucent line that crosses itself: drawn as a sprite (pieces that
  are not neighbors would both draw the crossing).

### 8. The display list follows the change (2026-11-30)

Commits: "Display list: runs of children are kept pieces ..." and the
commits after it.

Section 7 left this: in a list of 1,000 rows, a new label cost 3 µs of
update and 12 µs of display list. Two new counters measure the list:
`FrameStats::painted` (the nodes a list recorded) and
`FrameStats::reused` (the kept pieces it used again). `list_bench` got
new cases: a color, a hover, a node that moves, scrolling and a chart.

The first measurement: every small change recorded **134 nodes**. That
is all rows on the screen, also for a change in a row out of view. A row
has an icon and two texts, about 4 commands. A piece needs 12 commands.
So the list's piece was dropped, and every row in view was recorded
again. The list allocated 76 times per frame: one glyph list per text,
and the stack of the walk.

What changed (DESIGN 2.5.1, point 4):

1. **Runs of children.** A node with 16 or more children has them in
   runs of 4. A run is a kept piece with the rules of a piece. A change
   records the run of its row. Every other run in view is one command.
   A run is checked just before it is used: round numbers per node say
   if it holds. So a change does not search for the place of a child
   among 10,000 siblings.
2. **No allocations.** The list uses the stack of the walk, the glyph
   lists of the last list and the stack of `ink_of` again.
3. **Ink groups.** The groups of a parent note the place of each child.
   With that place, `ink_sync` finds the group of a changed child at
   once. Before, it looked through the children. When every group
   of a node is dropped, the groups of the node go.

`list_bench`, 1,000 rows (4,007 nodes), 1200 x 800. The table has the
display list in µs, the nodes recorded and the allocations of the
display list per frame. Each number is the median of 400 frames and of
three runs. Master and the branch ran in turns.

| Case | Before | After | Nodes before | after | Allocations before | after |
|---|---|---|---|---|---|---|
| the label of one row | 11.0 | 3.2 | 134 | 22 | 76 | 0 |
| the number of one row | 10.8 | 3.2 | 134 | 22 | 76 | 0 |
| the color of one icon | 11.4 | 3.3 | 134 | 22 | 76 | 0 |
| hover from row to row | 11.5 | 4.8 | 134 | 32 | 76 | 2 |
| an icon moves (`transform`) | 11.8 | 3.3 | 134 | 22 | 76 | 0 |
| the label of a row out of view (10,000 rows) | 16.2 | 2.5 | 134 | 6 | 75 | 0 |
| rows with no set height, one label | 10.7 | 2.7 | 129 | 18 | 74 | 0 |
| the 30 labels in view | 16.9 | 15.4 | 134 | 134 | 135 | 0 |
| all 1,000 labels | 105.4 | 85.2 | 134 | 134 | 2,075 | 1 |
| a chart next to the list (a drawing replaced) | 1.0 | 1.1 | 7 | 7 | 6 | 0 |
| the header label (700 x 500 window) | 1.0 | 1.4 | 6 | 7 | 9 | 0 |
| the list scrolls 40 px | 13.2 | 12.1 | 136 | 136 | 74 | 0 |

The 22 nodes of one change are the run of the row (4 rows of 4 nodes),
the list, and 6 nodes of the header. The header is in no piece: the root
has too few children for runs, and the header is too small for a piece.
That is the small constant of the work. It does not grow with the list.
When every run changes, the runs cost a map entry each, and the ink
groups gain. For 30 rows that is within the noise. For 1,000 rows the
list is 19% faster.

`interact_bench`, a form in an app shell (1,206 nodes), µs per frame:

| Interaction | display list before | after | GPU builder before | after | allocations per frame before | after |
|---|---|---|---|---|---|---|
| hover from row to row | 8.1 | 5.2 | 19.0 | 9.3 | 78 | 25 |
| one typed character | 2.2 | 1.7 | 7.7 | 6.8 | 63 | 54 |
| slider drag | 1.8 | 1.6 | 4.8 | 4.8 | 58 | 49 |
| one element turns | 3.4 | 3.1 | 7.3 | 7.3 | 106 | 91 |
| window 1 pixel wider | 26.6 | 27.6 | 23.2 | 23.3 | 2,611 | 2,542 |

The GPU builder gains as much as the list. A run that is kept is a list
the builder saw before, so it copies the instances of the run. In the
hover frame, the display list now makes 4.6 allocations (57 before). The
other allocations are the update's. A turning element records a layer
picture in every frame (23 allocations, layers.rs). That is not part of
this work.

`tree_bench` (tree view, 100,000 items), in µs: a click on a plain box
went from 41 to 20, and a click that selects from 44 to 25. Scroll steps
and fling frames stay the same within the noise. The widget of the tree
view places its rows, and it moves them in every frame. `label_bench`
(the frame rate label of `apps/showcase`) went from 3.2 to 3.4 µs.
`load_bench` (the first display list of a form of 2,385 nodes) went from
57 to 53 µs. Both are the same within the noise.

`virtual_bench` (100,000 rows, a scroll step of 7 px, update and
display list): `item-size` went from 0.020 to 0.018 ms, `virtual` from
0.015 to 0.014 ms, and `content-visibility` from 11.4 to 8.2 ms. In the
last one, many steps made the ink groups of 100,000 children again.

The bench in `bench/`: renderfi with `BENCH_PARTS=1` against egui, vsync
off, frame p50 in ms. renderfi is one binary with `RF_PAINT_RUNS=0` and
with the default, three runs each, in turns.

| Scenario | runs off | runs on | egui |
|---|---|---|---|
| dashboard | 0.101 | 0.101 | 0.158 |
| form | 0.064 | 0.039 | 0.336 |
| app | 0.068 | 0.048 | 0.741 |
| list | 0.192 | 0.192 | 0.291 |
| hello | | 0.025 | 0.133 |
| editor | | 0.250 | 38.8 |
| cards | | 0.988 | 1.39 |

The dashboard stays at 0.10 ms. Its nodes have few children, so it
gains only the allocations. Form and app lose a third of their frame.
The list scenario is a virtual list that makes its rows new as they
scroll in. No run holds there, and the frame is the same within the
noise.

Correctness: these tests ran on 10 seeds: `kept_tests`,
`random_changes_match_a_full_update`, `random_motion_matches_a_full_update`
and the bug hunts. `random_changes` also ran with `RF_CASES=3000`. The
kept test now also has runs of two or three children, and runs moved by
an offset in half of its cases. The random test found one fault on the
way: a transform inside a run that was moved. Three bug hunts fail on
master with the same seeds: `bughunt_moving_styles_match_a_full_update`
(seeds 3 and 10) and
`bughunt_changes_drawn_equal_everything_drawn_while_moving` (seed 4).
They are about the styles of a transition and a pixel of a moving node,
not the display list (fixed since: transitions over keyframes as in the
CSS cascade, no transition in a hidden node, and a focus scope that
restyles in the same update). A new test is `a_change_in_a_long_list_records_one_run`. It counts the
nodes recorded for a change in view and out of view, and for a scroll
with moves on.

**Exact scroll reuse: a run that only moved** (on by default,
`RF_PAINT_MOVES=0` turns it off). A run whose children are all in view,
moved by whole pixels, is used again with an offset. At first it was off,
because it was not exact. Two faults made other pixels than a new
recording (`tree_pictures`, seed 5):

1. Glyph places moved by an offset differed from a new recording in
   their last bits, and the CPU renderer drew a pixel at the edge of a
   glyph otherwise. Now a glyph run has an origin (`Cmd::Glyphs::origin`):
   the whole pixels of the text's layout box less the scroll offsets. The
   glyph places hold only the part within the pixel and the place in the
   text, so an offset cannot change them. Every backend adds the offset
   of a nested list to the origin first: the CPU renderer, the damage
   bounds and the GPU builder (Vulkan, Direct3D 12, Metal, WebGPU). A box
   snapped to the pixel grid is snapped before the scroll offset is taken
   off (`frame::snap_off`): its edges move with it. Moves are used at
   scales that are powers of two and with offsets on the pixel grid, where
   these numbers are exact; at other scales a moved run is recorded again.
2. A row at the edge of the view was counted as "in view" when any of it
   was. Parts of it that were all outside the clip were left out of the
   run, and the run, moved into the view, missed them (a row without its
   icon). Now every child of the run must have its ink inside the clip in
   the direction of the move.

`kept_tests::runs_moved_by_an_offset_are_exact` compares the list (bit
for bit) and the CPU pixels with a new recording at scales 1 and 2, rows
with heights and paddings in parts of a pixel. `tree_pictures` passes
with moves on (16 seeds). The random tests ran on 10 seeds with moves on
(`random_changes`, `selector_changes`, `random_motion`, the kept test,
`contain`), the bug hunts of moving styles and pixels on 20.

`list_bench` (1,000 rows), display list in µs, the median of three runs
in turns:

| Case | moves off | moves on | nodes off | on |
|---|---|---|---|---|
| the list scrolls 40 px | 12.4 | 4.8 | 136 | 34 |
| the label of one row | 2.9 | 2.9 | 22 | 22 |
| hover from row to row | 4.4 | 4.4 | 31.6 | 31.6 |

The scroll step costs 4.8 µs, not the 4.1 µs of the first, inexact
version: the run at each edge that is only partly in view is recorded
again (34 nodes, not 26). An origin per glyph run costs nothing that
the benches can see.

### 9. The graph editor with 190 curves (2026-11-30)

The modeler's graph editor was slow with CesiumMan open, on WebGPU and
on Vulkan. CesiumMan is the glTF sample of a walking man: 19 joints, 190
curves, 9120 keys. The bench is `graph_editor_costs` in
`apps/modeler/src/tests.rs`:
`cargo test --release -p modeler graph_editor_costs -- --ignored --nocapture`.
It runs the loop of main() on Vulkan without a window. The window is
1600x1000 and the graph is 1177x250 pixels. Each kind of step runs 40
times. The number is the median CPU time of a step: the input, the app,
the update, the timeline, the display list and the GPU renderer. The
wait for the GPU is not in it.

| Step (ms, median) | Before | After |
|---|---|---|
| at rest | no frame | no frame |
| pan the values (Shift+wheel) | 5.73 | 1.97 |
| zoom the values (Alt+wheel) | 5.70 | 1.77 |
| pan time (wheel, zoomed in) | 8.45 | 1.16 |
| zoom time (Ctrl+wheel) | 8.41 | 1.13 |
| move the playhead (the man moves too) | 7.36 | 1.56 |
| the pointer over the graph | 2.75 (24 of 40 drew) | 0.15 (16 of 40 drew) |
| the first frame of the graph: GPU build | 5.6 | 0.9 |
| atlas bytes uploaded per frame while panning time | 4,034,984 | 0 |
| sprites drawn by fatmap per frame while panning time | 222 | 0 |
| nodes in the UI | 16,631 | 7,511 |
| draw calls | 47 to 50 | 29 to 31 |

The causes and the changes:

1. **A node for each key.** The graph made a node for each of the 9120
   keys. A pan moved the box of these nodes. So each pan laid out and
   painted 9220 nodes: 1.2 ms of update and 1.5 ms of display list. Now
   the keys in view are boxes of the canvas drawing. A press on the
   graph finds the key under the pointer, with a binary search in time on
   each curve. The handles of the selected keys stay nodes.
2. **Curves that fell back to the atlas.** A curve began with a line of
   one point when the first key was out of view. The line pieces cannot
   draw such a line: with round caps it is a dot. Each segment out of
   view also started a new line. So, zoomed in, fatmap drew each curve
   into sprites in every frame: 4 MB of atlas a frame. Now a curve is one
   line without the segments out of view, and linear segments are lines,
   not curves.
3. **Translucent strokes** (rf-render). Before, a translucent stroke was
   drawn as pieces only when it was one line that runs one way. Now it
   can have many such lines when their boxes do not overlap
   (`Polylines::cannot_overlap`). The rows of a grid are such lines, and
   so are its columns. The graph draws the rows and the columns as two
   strokes.
4. **A volatile path that did not change** (rf-render). A path of a
   drawing that was set again is volatile. Fatmap drew such a path into
   the pages of one frame in every frame when it was not drawn as pieces
   (a fill, a dash, a translucent grid that crosses). That was so also
   when the path did not change. Now a volatile path that comes again the
   same in the next frame is kept like any other path (`Sprites::path`).
   The grid of a live chart needs this when the grid is translucent (see
   "the grid stays" above).
5. The graph sets an empty drawing when it is made. So its first real
   drawing is a replaced drawing too, and the curves are pieces from the
   first frame. Before, the frame that opened the graph drew 200 sprites
   and uploaded 5 MB of atlas.

Not done, and why:

- Pan and zoom as a transform of a kept drawing. Then the curves are not
  cut again. But a zoom scales in one direction only, and the line pieces
  cannot take that (the width would scale too). The part of the timeline
  in a pan step is now 0.3 to 0.7 ms.
- Only the curves of the selected joints by default, as in Blender. The
  speed is good with all curves. A click on a property or a layer already
  shows only its curves.

### 10. Scrolling a 3D scene with blurred layers (2026-11-30)

A user scrolled the showcase's Parallax demo in a window (Vulkan, 120
Hz) and the frame rate fell from 120 to 20. The demo is a night lake in
3D: 13 planes in a `preserve-3d` world with a perspective. Far planes
are blurred, and so is an aurora. Rays are under a mask. A blend mode and
a vignette cover the whole scene. At rest it animates and costs
little. The bench is `parallax_scroll_costs` in
`apps/showcase/tests/showcase.rs`:
`cargo test --release -p showcase parallax_scroll_costs -- --ignored --nocapture`.
It runs the showcase on Vulkan without a window, at 1280x800, scale 1,
120 frames a second. "scroll" turns a mouse wheel over the stage: a notch
each 4 frames, and the view glides, so the offsets have parts of a
pixel. "hover" moves the pointer over the zones that turn the camera.
The numbers are medians of 5 runs, old and new in turns, in µs per
frame. GPU all is the build, the recording, the submit and the wait for
the GPU.

| Case | CPU update + display list | GPU build | GPU all | Layers drawn / kept and moved | Effect passes (Mtexels) | Atlas bytes a frame |
|---|---|---|---|---|---|---|
| rest, before | 403 + 212 | 27 | 1415 | 2.0 / 16.0 | 3.0 (0.39) | 0 |
| rest, after | 556 + 293 | 37 | 1678 | 1.0 / 17.0 | 3.0 (0.39) | 0 |
| scroll, before | 819 + 386 | 5094 | 9938 | 23.8 / 0 | 36.3 (7.72) | 1,093,440 |
| scroll, after | 537 + 273 | 37 | 1661 | 2.8 / 16.0 | 5.3 (0.42) | 0 |
| hover, before | 1003 + 251 | 34 | 1870 | 2.4 / 15.7 | 3.5 (0.51) | 0 |
| hover, after | 1013 + 261 | 35 | 1907 | 1.0 / 17.0 | 3.0 (0.39) | 0 |
| scroll and hover, before | 1202 + 353 | 482 | 7220 | 23.8 / 0 | 36.3 (7.72) | 1,088,000 |
| scroll and hover, after | 1079 + 263 | 35 | 2259 | 2.8 / 16.0 | 5.3 (0.42) | 0 |

(The rest rows differ by noise: other builds ran on the machine. The
counts of layers and passes are exact.)

The causes and the changes:

1. **A scroll made every kept layer picture old** (renderfi). A scroll
   offset was a change "that the kept pictures do not follow by node",
   like a caret: every layer recorded its subtree again, with a new
   version. So the GPU drew every layer and its blur again, in every
   frame of a scroll. But a layer's picture holds its subtree from its
   own corner, and the clips above it do not cut it. So a scroll changes
   only the pictures of the layers at and above the scroll container
   (`FrameState::scrolled`). A layer inside it only moves. One case still
   makes all pictures old: a fixed or anchored node, which is placed
   from outside the tree order and can be inside any layer.
2. **A move by part of a pixel drew the layer again** (rf-render). The
   GPU keeps a layer's picture while its size and its place inside the
   first pixel stay the same. In a 3D scene the scroll moves the boxes
   inside the transform, and a gliding scroll moves them by parts of a
   pixel. Through a transform that animates or has a perspective, the
   picture is read with filtering and lands on no pixel grid anyway. Its
   grid now starts at the layer's corner, so any move keeps it. A layer
   with no transform stays on the device's pixel grid: a move by whole
   pixels keeps it, a move by a part of one draws it again (as before).
3. The same change keeps a layer whose own animation only moves it (the
   ripples of the lake): one layer less to draw in every frame at rest.

Two layers are still drawn in a frame of the scroll. The first is the
blurred bokeh plane. Its children float, so its content changes in every
frame, also at rest. The second is the colour grade over the scene
(`mix-blend-mode: soft-light`). It is on the pixel grid, so a glide that
stops at part of a pixel draws it again.

New counters for this (`BuildStats`, also in the profiler): `layers
drawn`, `layers reused`, `effect passes` and the texels they wrote.

Not done, and why:

- Scroll offsets snapped to device pixels in the display list (browsers
  do this). Then a glide also keeps a flat layer and its text. But every
  box in a scroll then moves by up to half a pixel. The hit tests and
  the tests see the old place. The 3D case did not need it.

### 11. A ported web page: what the web parity work cost, and what was taken back (2026-12-01)

Commits: "web_page_bench", "Selectors: the children a parent shows to
selectors are listed once", "A box does not look at all its children to
say that it is no text", "List markers follow the change", "A new
background of body styles the root once more", "A resize styles only the
nodes that use vw or vh", "set_list moves only the rows that are not in
their place", "nth-child rules restyle the children they can match",
"Styles changed after the shared copy was taken are shared again",
"Layout: the boxes of display: contents children need no map for a few
items".

Two days of CSS work for web parity went in without a look at the cost.
The review compared master with the commit before that work (`2ee168ae`,
2026-11-30 07:52) on a page as an agent ports it from a React app. The
other benches use renderfi's own elements and did not show the costs:
they are in the HTML preset, in `<repeat>`, in `vh`, in lists and in
long lists of rows.

The bench is `web_page_bench`:
`cargo run --release -p renderfi --example web_page_bench`. A dashboard
with the HTML preset: links with svg icons in a list, a search field, a
grid of 40 cards (heading, paragraph with spans and a link, buttons), a
table of 150 flex rows of `div` and `span`, a `<repeat>` of 40 rows. The
sheet has custom properties, `ch`, `calc()`, `:hover`, `:nth-child`,
`+` and `>`; the root has `height: 100vh`; inline styles use `var()`.
3,342 nodes, window 1440 x 900. It prints counted work per frame:
nodes styled, matched, laid out, sizes measured, texts shaped, nodes
painted, kept pieces reused, allocations. `RF_WEB_ALLOCS=1` names the
callers of the allocations of each case, `RF_WEB_ZONES=1` the trace
zones, `RF_WEB_ROWS` and `RF_WEB_FEED` make the table and the repeat
longer, `RF_WEB_PLAIN=1` takes `var()` out of the inline styles (the
build before could not read it there).

Update time in microseconds: the least of five runs, old and new in
turns. "Before" is `2ee168ae`, "master" is master of 2026-12-01 01:00
before the fixes, "now" is with them. The counts are of "now"; a count
in brackets is the one before the fixes.

| Case | Before | Master | Now | Styled now | Laid out now |
|---|---|---|---|---|---|
| first update | 10,600 | 13,400 | 8,600 | all | all |
| idle frame | 0.1 | 0.2 | 0.2 | 0 | 0 |
| hover from row to row | 6.3 | 16.8 | 5.0 | 2 | 0 |
| one typed character | 20.1 | 17.2 | 7.4 | 1 | 1 |
| window 1 pixel wider | 4,077 | 6,142 | 872 | 2 (3,258) | 707 |
| class on the root that changes the padding of rows and cards | 970 | 1,864 | 1,115 | 199 | 380 |
| class on one row | 28.2 | 28.5 | 15.2 | 4 | 4 |
| one field of a row of the repeat | 21.7 | 17.9 | 8.5 | 1 | 1 |
| the list of the repeat set again with one more row | 262 | 333 | 76 | 6 (354) | 7 |
| theme: a class on `html` gives every variable a new value | 4,465 | 5,320 | 2,573 | 3,643 (7,284) | 1 |
| inline style of one node (no `var()`) | 2.4 | 10.9 | 1.7 | 1 | 0 |
| inline style of one node with `var()` | - | 13.3 | 4.5 | 1 | 0 |
| a font is added | 7,630 | 9,239 | 6,566 | all | 2,306 |

Longer lists (`RF_WEB_ROWS`, `RF_WEB_FEED`), update in milliseconds:

| Case | Before | Master | Now |
|---|---|---|---|
| first update, repeat of 1,000 rows | 17.0 | 48.2 | 17.4 |
| first update, repeat of 4,000 rows | 67.7 | 308 | 55.4 |
| one more row for a repeat of 4,000 rows (`set_list`) | 18.8 (20,154 styled) | 23.5 | 2.3 (6 styled) |
| theme switch, repeat of 4,000 rows | 24.0 (42,964 styled) | 30.2 | 17.0 (21,483 styled) |
| first update, table of 2,000 rows (26,000 nodes) | 133 | 174 | 81 |
| class that lays out the 2,000 rows again | 21 | 82 | 13 |
| window 1 pixel wider, 2,000 rows | 54 (27,780 styled) | 80 | 14 (2 styled) |

`list_bench skip` (10,000 plain rows, 40,007 nodes) shows the same trap:
its first update took 83 ms before the parity work, about 1,300 ms on
master, and takes 91 ms now.

With the fixes of section 12 (the display list) on top, the same page:
a hover from row to row records 38 nodes where it recorded 319 (list
6.5 us, was 42 us), a scroll step records 76 where it recorded 435
(11.5 us, was 59 us), a class on one row costs 14 us of update and 7 us
of list (25 and 38 before).

What was found, and what was done:

- **Two walks over all children per child** (new, quadratic). Since
  `<show>` and `<repeat>` are no elements for selectors, every node asked
  for its place among the children selectors see with a walk over its
  parent's children (`El::sibling_position`, the match memo), and
  `text_leaf` looked for words among the children of a box before it
  asked whether the box is a span. A parent with n children cost n * n.
  Now the lists are kept per parent while its children are styled
  (`El::with_seen`), and a box says no at once.
- **List markers** (new). Every update that styled a node looked at
  every list item. Now only at the items that can have changed.
- **`vh` and `vw`** (old). One use made each resize style every node.
  Now only the nodes that use them (`viewport_nodes`).
- **The page background** (old, HTML preset). A new background of `body`
  styled the whole page a second time: at the first update and at every
  theme switch. Now the root alone (`own_dirty`).
- **`set_list`** (old). A list set again as a whole moved every row,
  which styles every row. Now only rows that are out of place move.
- **`:nth-child()`** (old). One such rule in the sheets made every
  change of a child list style all children. Now the children the rule
  can match, from the first change on.
- **Shared styles** (new). The anonymous text of every flex container
  had a style copy of its own.
- **`display: contents` children** (new). Every layout of a flex
  container with loose text made a hash map.

Still slower than before the parity work, and not fixed:

- The class change that lays out 380 nodes: 1,115 us against 970, and
  3,243 allocations against 1,780. The places and final text of the
  nodes (`ui.text.place`) take 420 us where the whole text phase took
  174 us. About 50 us of it is `text-decoration-skip-ink` for the 40
  underlined links (made again for text whose layout did not change).
  `Ctx::finish` and `split_into` in rf-layout make 4 allocations per
  flex container that has loose text.
- A new font: 2,306 nodes laid out against 1,934.
- A node with `var()` in its `style` attribute has a sheet of its own:
  4.5 us against 1.7 us for a new inline style, and a theme switch makes
  4,988 allocations against 2,794 for the 198 such nodes of the page.
- `border: 1px solid var(--line)` is split into its longhands again for
  each of its 12 longhands in every cascade (`shorthand::find_longhand`):
  about 1,000 allocations of a theme switch.

The random tests (`random_changes_match_a_full_update` and the others
with `random_` in their name) give the same result before and after the
fixes for the seeds 1 to 7 and the default seeds. With the seeds 1, 4, 5
and 7 they fail on master before these fixes too: boxes and spans inside
text differ between an update and a full layout.

The showcase: `idle_audit` (`cargo test --release -p showcase --test
idle_loop idle_audit -- --ignored --nocapture`) opens each of the 155
demos and counts the frames of one second at rest. 105 demos draw none.
50 draw: the demos that show motion, and three that are marked as still
(`widgets/progress`, `widgets/property-grid`, `skinning/icons`).
### 12. A review of the rendering path (2026-12-01)

This is a review of the display list, the GPU builder and the layers.
It came after the web parity work of 2026-11-30. The baseline is commit
2ee168ae (2026-11-30 07:52). Other builds ran on the machine. So the
tables give counted work first. Times are medians of runs in turns.

**Before and now, by case**

| Case | Bench | Before | Now | Verdict |
|---|---|---|---|---|
| idle | `idle_loop` (the real loop) | no frame | no frame | The same. `needs_render` is false. No list and no GPU frame is made. |
| idle, the builder called again | `interact_bench` wake, GPU build | 22.5 µs, 522 instances, 2 clips | 23.3 µs, 522 instances, 20 clips | The bench calls `Builder::build` in every frame. An app does not. A list that never changed has no kept piece. All of it is walked. |
| hover | `interact_bench`, list + GPU build | 5.6 + 10.2 µs | 4.5 + 9.0 µs | the same or better |
| type | `interact_bench`, list + GPU build | 1.9 + 7.7 µs | 1.8 + 7.5 µs | the same |
| slider | `interact_bench`, GPU build | 5.2 µs, 638 instances | 0.9 µs, 560 instances | better: the slider draws fewer instances |
| hover, color, scroll, heavy panel | `paint_bench` on Vulkan, GPU build | 25, 5, 83, 5 µs | 24, 6, 79, 6 µs | The same. Bytes written, draw calls and pixels drawn are equal in every case. |
| one label of 1,000 rows | `list_bench`, list | 3.2 µs, 22 nodes | 3.8 µs, 27 nodes | 5 nodes more: see "The header" |
| scroll of 1,000 rows | `list_bench`, list | 7.0 µs, 35 nodes | 7.3 µs, 40 nodes | the same 5 nodes |
| parallax scroll | `parallax_scroll_costs` | 2.8 layers, 5.3 passes, 0.42 Mtexels | the same counts | the same |
| graph editor | `graph_editor_costs` | 19,981 and 13,147 instances, 29 to 31 draws, 0 atlas bytes | the same counts | The same. The best value pan is 2.0 ms, as in section 9. |

**The clips of the form.** The form has 18 new clips, one for each
`<input>`. An input now cuts its line at its padding box in every case.
The commit is "The line of an input sits in the middle of its box". The cost
is 36 commands and 2,304 bytes of clip entries. That is 0.8 µs of the
23 µs of a full build. No batch breaks: the frame is 1 batch before and
now. The clips stay. When the text is longer than the field, the clip is
needed. A glyph can also reach a pixel past its box.

**The header.** `DisplayList::pop_clip` now takes an empty clip out of
the list. The header of `list_bench` had two such clips. Without them
its weight is 11. A kept piece needs 12. So its 5 nodes are recorded in
every list (0.6 µs). This is a property of the bench.

**Found and fixed**

1. **A table in a page that scrolls recorded every row** (frame.rs,
   `own_ink`). A box with a decoration had no ink bounds. A decoration
   is a border on one side, corners that differ, a gradient, a shadow or
   an outline. Such a box was never left out of the list. The nodes
   above it were not left out either. A table whose rows have
   `border-top` recorded all its rows in every list. Now such a box has
   bounds: its border box, made larger by its outer shadows and its
   outline (`deco_reach`). A box with a border image still has none.
2. **Rows moved with a scroll only as children of the scroll container**
   (frame.rs, `QUIET_SCROLL`). A run of rows that scrolled by whole
   pixels is used again at an offset (section 8). In a web page the rows
   are deeper: page, content, table, rows. Now a run moves at any depth
   below the scroll container.
3. **A replaced drawing made every kept layer picture old** (frame.rs,
   `repaint_drawing`). Section 10 fixed this for a scroll.
   `Ui::set_drawing` still did it. With a live chart in the window, every
   layer recorded its subtree again in every frame. The GPU then drew
   every layer and its blur again. Only a canvas reads a drawing, and
   the painted canvases are known. Now only the layers that hold a
   canvas of that drawing are recorded again.
4. **The same drawing set again** (lib.rs, `Prepared::same_as`). Some
   apps set their chart in every frame, also with no new value. Each call
   made a new list and a GPU frame. Now an equal drawing asks for nothing.
5. **A gradient with more than 20 stops in a color space other than
   sRGB did not end** (rf-core, `MaskImage::stops_in`). The count
   `20 - stops` went below zero. The list of stops grew until the memory
   was full.

`web_page_bench` is a dashboard of 3,342 nodes with the HTML preset. It
has 150 table rows with a line between them, in
`.content { overflow: auto }`.

| Case | | list µs | GPU build µs | nodes recorded | pieces used again | allocations |
|---|---|---|---|---|---|---|
| hover from row to row | before | 44.3 | 13.3 | 324 | 13 | 320 |
| | after | 7.7 | 8.8 | 54 | 13 | 185 |
| the page scrolls 40 px | before | 64.0 | 76.3 | 541 | 2 | 209 |
| | after | 13.4 | 81.1 | 92 | 5.7 | 41 |
| a class on one row | before | 42.0 | 12.7 | 302 | 16 | 364 |
| | after | 6.0 | 8.1 | 32 | 10 | 229 |
| 2,000 rows: hover | before | 569 | | 4,042 | 12 | 2,037 |
| | after | 13.7 | 10.3 | 54 | 13 | 185 |
| 2,000 rows: scroll | before | 535 | | 4,243 | | |
| | after | 13.4 | 86.6 | 92 | 5.7 | 41 |

The first list of the page has 362 commands and not 497. The GPU build
of a scroll step does not gain. A run at another offset has other
instances, so the builder makes them again.

`parallax_scroll_costs` has a new case, "live drawing". The scene is at
rest. The app replaces a drawing in every frame. No node of the scene
shows that drawing.

| | layers drawn | effect passes | texels | record µs | GPU all µs |
|---|---|---|---|---|---|
| rest | 1.0 | 3.0 | 0.39 M | 21 | 731 |
| live drawing, before | 23.0 | 34.0 | 7.63 M | 113 | 1,697 |
| live drawing, after | 1.2 | 3.3 | 0.45 M | as rest | as rest |

The 0.2 comes from the first frame. A drawing that is set for the first
time still makes every picture old. The run after had more load on the
machine: the scene at rest took 2.1 ms and with the live drawing 2.0 ms
(medians of 5 runs). Before, the live drawing took 2.3 times the time
of the scene at rest.

A new counter is `BuildStats::stored_instances`. It counts the instances
that the GPU builder copied into new kept pieces in a frame.
`interact_bench` prints it next to the instances taken from kept pieces.
The counter shows that this copy is not a cost. It is 0 to 43 instances
a frame, with 2 or 3 allocations, for the run of the changed row.

**Found and not fixed** (measured where a number is given)

- **Other changes still make every layer picture old**
  (`FrameState::layers_stale`). New pixels do it (`set_image`, for a
  video or a 3D view). The caret and the selection do it. So do a scroll
  bar below the pointer, a pose of a motion value, a layout glide and
  `offset-path`. With a blurred scene in the window, each such frame
  costs what "live drawing, before" costs. The fix is the one of the
  scroll and of the drawing: note the node (`touch`). Pixels need care.
  A background, a mask and a border image read pixels too. Those nodes
  are not known as the picture nodes are.
- **A rounded clip that leaves the box of the rounded clip around it is
  a layer** (rf-render, `round_inside`). The cause is the commit "a
  rounded clip inside a rounded clip keeps the outer corners". An example
  is a rounded card that scrolls over the edge of a rounded scroll
  container. The frame then has 3 steps and not 1. It has 2 pool textures
  as large as the card: 192 KB for 380 x 70 pixels. All of the target is
  drawn again, and the piece around the card is not kept. The layer is
  needed only for a card that reaches into a corner square of the outer
  box. At the straight edges the bounds of the clip do the cut. A fix
  changes the pixels of such a card: it gets a plain clip and LCD text,
  as a card that is all inside has now. So the fix was not made here.
- **A frame with a 3D transform is drawn in full** (`keep.space`). A
  hover over the demo list in `apps/showcase` draws 0.01 Mpixels. With
  the card flip demo open it draws 1.05 Mpixels. The GPU time is 315 µs
  and not 153 µs.
- **A drawing is one list.** A hover in the graph editor changes one
  key. The builder then cuts the 190 curves into 13,000 line pieces
  again (265 µs of GPU build). A drawing made of runs of items, each a
  list of its own, keeps the instances of the curves that did not change.
- **Colors of a gradient in another color space** (`Interp::mix`). Each
  added stop is a CSS text that is made and then parsed. A gradient has
  up to 18 of them each time its box is recorded.
- These come from reading the code. They are not measured.
  - An SVG keeps 6 pictures for CSS paint values. A miss parses the SVG
    again and makes new paths, and so new sprites in the atlas. A `fill`
    transition does this in every frame.
  - A border image scales the whole picture once for each piece.
  - A gradient mask is a sprite as large as the box, in a kept atlas
    page. A masked box that changes its size fills the atlas.
  - A COLR emoji is drawn again for each text color.
  - The atlas drops nothing until it is 64 MB. Then it drops everything.
  - `clip_shape` builds the shape of a `clip-path` in every list that
    reaches the node.
  - A node with `background-attachment` is recorded in every list.
### 13. Memory review (2026-12-01)

A review of what the engine holds in memory: per node, in its caches,
and over many frames. An allocator in the bench counts the numbers (live
bytes, allocations), so a busy machine does not change them. The
resident numbers are `VmRSS` and `VmHWM` of the bench's process.

The bench is `memory_pages` (`crates/renderfi/examples`). It makes a
page as a web app renders it with the HTML preset:

- a header and a side bar,
- a grid of cards: divs and spans, flex and grid, `style` attributes
  with `var()`, an inline svg icon in each card,
- each card sets `--accent` to one of six colors,
- a list made by `<repeat>`.

The frames go through the GPU builder. There is no window. "Before" is
master at 9750fc73. The baseline is 2ee168ae (2026-11-30, before the
work on web parity). The baseline did not read `var()` in a `style`
attribute, so its page has plain values there. It also made 6% more
nodes from the same markup. "Now" is this work with master of
2026-12-01 merged in. That master makes 5% more nodes from the markup
than "before".

| The page | Baseline | Before | Now |
|---|---|---|---|
| Small page: nodes | 3,004 | 2,824 | 2,966 |
| live heap after the first frames | 19.1 MB | 20.3 MB | 15.9 MB |
| resident | 24.4 MB | 26.8 MB | 22.5 MB |
| styles (`ComputedStyle`) | 1,871 | 2,458 | 107 |
| sheets (results of the cascade) | 1,581 | 1,864 | 102 |
| Big page: nodes | 29,266 | 27,466 | 28,887 |
| live heap after the first frames | 94.7 MB | 95.5 MB | 49.2 MB |
| bytes per node (heap of the page / nodes) | 3,202 | 3,430 | 1,661 |
| resident | 99.6 MB | 116.3 MB | 66.4 MB |
| styles | 18,498 | 24,201 | 107 |
| vector pictures (the icon) | 1,421 | 1,421 | 1 |
| small page, 1,000 frames that replace the rows of the list: growth of the layout cache | 4.4 MB | 6.6 MB | 43 KB |
| a frame at rest: allocations | 0 | 0 | 0 |
| the pointer moves over the cards: allocations per frame | 245 | 278 | 11 |

Where the bytes of the big page are now (`Ui::memory_usage`, bytes per
node):

| Part | Bytes per node |
|---|---|
| the layout cache | 432 |
| text layouts | 420 |
| the node tree | 192 |
| the boxes | 156 |
| the glyph atlas of the GPU builder (one page of 4 MB) | 145 |
| styles, sheets and variables | 23 |
| data bindings | 19 |
| the display list | 12 |

Bytes per node by kind (`interact_bench -- memory`, 2,000 of each, every
text is new). These numbers are the same as at the baseline. The fixes
below change only the form row. The other kinds shared their styles
already.

| Kind | Baseline | Now |
|---|---|---|
| box, no class | 657 | 657 |
| box, one class | 689 | 689 |
| text | 5,392 | 5,484 |
| button (2 nodes) | 3,003 | 3,049 |
| checkbox (4 nodes) | 2,023 | 2,064 |
| input | 2,131 | 2,118 |
| slider (5 nodes) | 968 | 973 |
| select, 3 options (6 nodes) | 852 | 851 |
| form row (3 nodes) | 1,819 | 1,526 |

The sizes of the structs in bytes: `Node` 88, `NodeLayout` 112,
`ComputedStyle` 616 (baseline 584), `rf_layout::Style` 392 (baseline
376), `TextLayout` 136, a display list `Cmd` 200, a signal 104.

**What was fixed** (one commit each, each with a test):

1. **Nodes with the same own declarations share one sheet.** A custom
   property or a `var()` in a `style` attribute goes through the cascade.
   Such a node got a sheet and a set of variables of its own. The sheets
   below it are kept by the address of the parent's variables. So
   nothing below a card that sets `--accent` was shared. The own
   declarations are now part of the key of the sheet cache. Small page:
   1,864 sheets to 96, 144 sets of variables to 8, 2,458 styles to 826.
   Big page: 95.5 to 70.8 MB.
2. **A style changed after it was shared is shared again.** A span in a
   flex row gets the display of a box (CSS blockification). The node
   copied the shared style and kept the copy, 616 bytes. The copy is now
   compared with the style of the last node like it. 826 styles to 101.
3. **A repeat or show keeps only its own markup.** Its template held the
   whole parsed document: 12 MB for the big page (971 KB of markup). It
   now gets a small document with its own nodes (`Document::subtrees`).
4. **One picture per inline SVG source.** Each inline `<svg>` was parsed
   and kept under the name of its node, and never taken away. 20 new
   rows with an icon, 200 times, left 4,001 pictures. Each new picture
   also styled the whole tree again. The name now comes from the source.
5. **The layout cache takes its dead entries out.** A node that is
   measured in more than four ways keeps the other sizes in a map, by
   the node's generation. The entries of old generations stayed until
   the map held 65,536 of them (6.6 MB). Then all went, the live ones
   too. Now the map is cleaned at twice its live entries, and only the
   dead ones go.
6. **A short text that fits its width is kept once.** Take a text under
   64 bytes that is first asked for with a width (a label in a column).
   It kept its shaped form and a layout for that width. It is now laid
   out without a width first. If it fits, nothing more is kept. Form
   row: 1,854 to 1,526 bytes per node. Big page: text layouts 13.4 to
   11.7 MB.
7. **The `showcase` gives the rows of its long lists back.** A demo that
   is not shown has no rows now. The heap after a round through all
   demos: 165 MB before, 121 MB now.

The tests that keep it:

- `tests/memory_pages.rs`: the page costs under 2,300 bytes per node
  (1,962 now).
  1,900 nodes have at most 160 styles, 160 sheets and 12 sets of
  variables. A frame at rest allocates nothing. 1,000 frames that
  replace rows do not grow the heap. Rows with an icon that come and go
  leave one picture.
- the layout cache: `dead_overflow_entries_do_not_pile_up`.
- rf-markup: `subtrees_keep_the_nodes_their_order_and_their_files`.
- the text cache: `a_short_text_that_fits_its_width_is_kept_once`.
- `apps/showcase/tests/memory.rs`: four rounds through all demos in the
  real loop.

**The `showcase` and the modeler.** The `showcase` runs on the headless
platform with the CPU renderer:

| | Heap | Resident |
|---|---|---|
| the first demo (671 nodes) | 32 MB | 69 MB |
| after every demo was opened once | 121 MB (peak 165 MB) | 219 MB |

57 MB of the resident memory are font files mapped from disk. A turn of
the loop at rest makes 5 small allocations: the headless platform's list
of windows, the claims of the tool add-ins (3) and one in
`Widgets::frame`.

The modeler runs on Vulkan, off screen (`memory_with_gltf`):

| Scene | Resident |
|---|---|
| empty | 92 MB |
| Fox | 118 MB |
| CesiumMan (7,506 nodes with the timeline) | 131 MB |
| DamagedHelmet (3.8 MB on disk) | 336 MB |

DamagedHelmet holds 151 MB of GPU images and 102 MB of GPU buffers. The
atlas pages have a copy on the CPU: 42 MB in the modeler.

**Found and not fixed** (the biggest first):

| What | Numbers | A way to fix it |
|---|---|---|
| A data list makes a signal for every field of every row, shown or not | 309 bytes for each value. The list of 100,000 rows with 3 fields in the `showcase` holds 93 MB. After the list is emptied 55 MB stay. The table of signals has free slots, and it only gets shorter from its end | Keep the rows as rows. Make the signals of a row at the time a binding reads it. A virtual list then costs what its rows on screen cost |
| The layout cache | 337 to 454 bytes per node. A slot has 80 bytes. A node has about three measured sizes of 72 bytes each. The vectors grow by doubling (9.4 MB for one of them on the big page) | Keep a measured size in 40 bytes (most parts of a key are "not set"). Let the big vectors grow by a quarter |
| Text layouts | 442 to 1,070 bytes per node of the page. About 5 KB for a text node with a text of its own in an app with the widget sheet. A paragraph of 95 characters holds 11 KB: its shaped form and three layouts of 2.8 KB each (min-content, max-content, its box). A key of the cache has 216 bytes | Keep only the size for a layout that was made to measure. Keep a glyph in 24 bytes, not 32 (`cluster` as u32). Keep one key for a text and its layouts |
| The types of the HTML preset | 2.9 MB for each `Ui` (1.1 MB for the built-in types). Each of about 130 types has its own copy of the table of all properties | A type keeps the properties it adds and shares the table of its base |
| The glyph atlas of the GPU builder keeps a copy on the CPU | 4 MB a page: 4 MB for the HTML page, 42 MB in the modeler | For the renderer: drop the copy after the upload, or keep only the rows that change |
| GPU buffers of the modeler with DamagedHelmet | 102 MB for a model of 3.8 MB | For the renderer |
| Tables that only grow (found by reading the code, not measured). The tables of `calc()` texts in `rf_layout::expr` and `rf_core::math` keep one entry for each text for the life of the process. `Animator::parsed` keeps one for each `transition` or `animation` text. `InputState::scroll` and the frame's maps `offsets`, `var_movers` and `placer_sizes` keep destroyed nodes. `Ui::images` and the image cache keep one entry for each `src` ever shown | small per entry | Take the entries of destroyed nodes out in `drop_detached`, as for the other per-node tables. Give the text tables a limit, as `clip_urls` has |
| The loop of an rf-app app at rest | 3 small allocations per turn (the claims of the tool add-ins) and 1 in `Widgets::frame` | Fill a list that the host keeps |

`interact_bench -- memory` also prints the time of the first update per
item. For 2,000 boxes in one parent it is 17.6 µs now. It was 1.3 µs at
the baseline. A text: 5.8 µs now, 10.9 µs then. That is not a matter of
memory. It is noted here for the work on layout speed.

### 14. Custom properties that change on many boxes: a carousel (2026-12-01)

A port of a React app (the Play screen of the Litty app) has a shelf of
books that a finger drags left and right. Each step writes every row of
the list again (`set_list`): each book gets new numbers in `--bk-*`
custom properties, and the sheet turns them into a `transform` with
`calc(var(--bk-*))`. The card of the book in front and its neighbours is
in a `<show>`, so two cards come and go in each step. The user measured
about 100 ms of `ui.update` per step, 71 ms of it in `ui.style`. Chrome
is much faster.

The bench is the port's own code, headless: the Play screen with the mock
backend, the step action and one `ui.update` (a test in a copy of the
port, `tests/shelf_bench.rs`, not in this repository). The machine was
loaded (load average 20), so the counts tell more than the times.
"Before" is 17b01a78.

| Case | Before | Now |
|---|---|---|
| 5 books: update per step (median) | 14.9 ms | 1.5 ms |
| 5 books: nodes styled, of them matched | 783, 766 (the whole page has 922) | 194, 58 (72 kept their style) |
| 5 books: allocations per step | 61,128 | 9,963 |
| 15 books: update per step | 19.1 ms | 2.2 ms |
| 15 books, reduced motion (no transitions) | 22.3 ms | 2.4 ms |
| 30 books: update per step | 25.5 ms | 3.5 ms |
| 30 books: nodes styled, matched, allocations | 1,519, 1,449, 162,041 | 686 (446 kept), 122, 38,253 |
| 30 books: a frame of the transitions after a step | 1.90 ms | 0.30 ms |

`crates/renderfi/tests/var_budget.rs` keeps it, with counts: a shelf of
20 books in the HTML preset. Before: 584 nodes styled and matched per
step (the whole page). Now: 48 styled in full, 130 kept their style, 46
matched. At the end the page is compared with the same page made from
nothing.

`web_page_bench`, before and now (µs, median; the machine was loaded):
the theme switch (a class on `html` gives every variable a new value)
3,064 and 2,269, with 3,117 and 1 nodes matched. The other cases have
the same counts; their times are the same or lower.

What was found, and what was done:

- **A card that comes or goes restyled the whole page** (new). A child
  that was taken out with children of its own (`deep`) could have had
  anything below it, so every `:has()` rule whose argument looks below
  the children fitted it. The port's sheets have
  `html:has(.sheet-backdrop:not(...)) .chrome--global::before`, and a
  pseudo-element there restyles all of the subtree of `html`. Now a
  removed child keeps what selectors can see of the nodes below it (tag,
  id, class and which properties are set, 256 nodes at most:
  `RemovedChild::below`). The new nodes are all looked at too (there was
  a limit of 64). An attribute in a `:has()` argument counts as well
  (`:has([data-preview-box])` fitted every node).
- **`:has()` was matched before the rest of its selector** (new).
  `html[data-preview] body *:not(..., :has([data-preview-box]))` walked
  below every node that was matched, on a page that has no
  `data-preview`. Now a compound with a `:has()` checks it last, when
  the compounds to its left fit (`selector::Part`).
- **New custom properties on a node matched every node below it again**
  (old). A sheet was kept only for the same map of parent variables.
  Now a sheet knows which variables its values read
  (`StyleIndex::var_reads`: nothing, some by name, or any). A node whose
  sheet reads none of the variables that changed keeps its style; its
  children get the new variables (`FrameState::pass_vars_on`). A node
  whose values read them gets new values from the rules it matched
  before, without matching (`Sheet::rules` keeps them). A `style()`
  container query matches with the variables: with one in the sheets,
  nodes are matched again as before.
- **`font: inherit` restyled the node whenever its parent was styled**
  (old). Now only when what the parent declares for those properties
  changed (`FrameState::inheriting` keeps the properties). A transition
  that runs on the parent does not change what it declares.
- **Two maps of 350 variables were compared for each node** (old):
  "are the variables the same as before" and "did what the children
  inherit change". Now the answer for a pair of maps is kept for the
  style pass (`StylePass::same_vars`): the nodes of one book compare the
  same pair.
- **`::before` and `::after` content looked at every such rule for each
  styled node** (old). Now the rules are in buckets by the id, class
  and tag of their compound, as the other rules are.

Not done:

- A node with custom properties of its own copies the map of its
  parent's variables (`resolve_vars`): about 700 allocations for each
  book in each step with the port's 350 variables. A map that keeps only
  the node's own variables and points to its parent's would take this
  away. `Vars` is a public type with about 100 users, so it waits.
- The books with a running transition are styled in each frame of it.

### 15. A long page of pictures: a scroll frame costs what is in view (2026-12-02)

The demo app of renderfi is fast on an iPhone. A large React port is
slow: the News page of the Litty app, which is long and has many
pictures. It gets slower with each card. So the cost of a scroll frame
grew with the length of the page.

The bench is `cargo run --release -p renderfi --example scale_bench`. It
makes a news feed of the HTML preset at 390 x 844 CSS px. A CSS px is 3
device px (2 with `RF_SCALE_DENSITY=2`). The feed has N cards, from 10 to
400. Each card is a rounded box with `overflow: hidden`. It holds an
`<img>` with `object-fit: cover` (a JPEG of 480 x 320, one file per
card). It also holds a positioned badge with a `z-index`, a title, a deck
of two lines and a chip. The feed is a scroll container. With
`RF_SCALE_DOC=1` the document scrolls, under a sticky top bar and a fixed
tab bar. A finger flings the feed at 120 Hz. The bench prints, per frame,
the update and its parts, the display list, the GPU build and counted
work.

The table is for the scroll container at 3 device px per CSS px. Times
are in µs, the median of 480 frames. The machine was loaded. Counts are
per frame. "Before" is ef6f52d7.

| N | update before | now | list before | now | painted before | now | commands before | now | allocations before | now |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 6 | 3 | 9 | 6 | 106 | 42 | 111 | 46 | 110 | 38 |
| 50 | 22 | 3 | 33 | 8 | 426 | 42 | 431 | 46 | 440 | 42 |
| 100 | 41 | 4 | 62 | 11 | 826 | 42 | 831 | 46 | 841 | 43 |
| 200 | 83 | 4 | 125 | 18 | 1,626 | 42 | 1,631 | 46 | 1,642 | 45 |
| 400 | 182 | 4 | 279 | 29 | 3,226 | 42 | 3,231 | 46 | 3,244 | 48 |

- The GPU build took 23 to 88 µs before. Now it takes 21 µs for every N.
- For N = 200 the 95th percentile of the update was 87 µs. Now it is 6 µs.
  The worst frames (about 200 µs) are the ones in which decoded pictures
  arrive.
- With the document as the scroller the result is the same. For N = 400
  the update was 151 µs and is 5 µs. The nodes painted were 3,230 and are
  50.
- At 2 device px per CSS px the counts are the same.

Memory: a picture is 600 KB decoded (480 x 320 x 4), in one CPU copy.
Before, every picture below the view counted as "near" (see below). So all
of them were decoded. With 400 cards the cache went to 238 MB, over its
budget of 128 MB. Now about 14 pictures are decoded at a time (8.4 MB).
The peak while the feed is flung through is 68 MB. A picture out of use
for 10 s (2 s on a phone) is dropped.

The port was measured headless with its own `cargo perf`, on a copy of
it: 393 x 852 at 3x, the mock backend. The numbers are ms per frame, the
median.

| Run | Before | Now |
|---|---|---|
| News, as the app is (it makes its feed again in every frame) | 17.6 | 14.4 |
| News, with that loop of the app taken out | 11.7 | 5.6 to 6.2 |
| News: the display list | 2.7 | 0.8 |
| News: nodes painted per scroll frame | 9,294 | 1,121 |
| scale-10, 50, 100, 200 (cards with the app's `<pic>`) | 0.17, 0.25, 0.66, 1.02 | 0.18, 0.24, 0.42, 0.73 |

What was found, and what was done (in `crates/renderfi/src/`):

- **The image cache placed every picture in every scroll frame.** This is
  `image_cache_pass` in `image_cache.rs`, which used
  `FrameState::screen_boxes`. For each `image` node it walked to the root,
  with 8 allocations, also for the nodes far away. That was 238 µs per
  frame for 400 pictures. Now a walk goes down the tree only into what
  draws near the view (`FrameState::near_images`). It uses the ink bounds
  that the display list culls with. It follows 2D transforms. The nodes
  below a 3D transform or a fixed, sticky or lifted box are placed one by
  one (`image_boxes`). So are the nodes laid out since the last pass.
- **Every picture below the view was "near".** A card that clips
  (`overflow: hidden`) made the view of its picture empty. The distance to
  an empty view was 0. Now a picture is near if it is in the room
  around each box that clips it and around the window (`ImageSeen`).
- **The display list walked to every box with a `z-index` in every
  frame.** Such a box is drawn from the layer of its stacking context,
  through the nodes between. Nothing was culled on that way. The nodes
  above such a box (`lift_path`) were never culled either. Now the walk
  toward it carries the clip. A box whose way is all outside the clip is
  not entered (`lifted_far`, one step per card). The nodes of `lift_path`
  are culled like the rest. The hit test prunes with the same bounds.
- **A box moved by a transform made its whole subtree "draw anywhere"**
  (`ink_of`). A card with a slide track (`transform: translateX(...)`) was
  never culled. Now a plain 2D transform at rest turns the bounds
  (`turn_of`).
- **Nothing was culled below a transform or inside a layer.** Below a 2D
  transform, the clip is now turned into the node's coordinates. A layer
  (`will-change`, a fade, `isolation`) now records the part of its subtree
  near the view: the view grown by its size. If the view leaves that part,
  the layer records again (`Chunk::view`). A layer that fits in that part
  keeps all of it.
- **Scroll offsets were painted between device pixels.** Each fling frame
  moved every box by a part of a pixel, so kept pieces and layers were made
  again. The display list now paints a scroll offset on the device pixel
  grid, as browsers do (`on_grid`).
- **The layers were made again whenever one node was styled.**
  `build_layers` walks to the root and sorts, for every lifted node. Now it
  runs only after a change of the tree, the lifted nodes, the top layer,
  the styles on `lift_path` or the layout (`layers_wanted`).
- **The intersection observers walked to the root for the parent of each
  observed node** (`observer_view` in `observe.rs`). Now the steps are kept
  per node for the pass. With the window as the root, the pass looks
  at two kinds of parents only. These are the parents near the view
  (`near_nodes`) and the parents with a node in view. A scroll frame no
  longer runs the resize observers: a move of the view changes no size.
- **Animated images looked at every node of the page in each frame**
  (`playing_images`). Now they look only at the nodes that show pixels.
- **`FrameStats` kept the times of the last update that did work** in an
  update that did nothing. The "style" time of a scroll frame was an old
  one.
- Gap 521: two scroll nodes that moved together gave the same view key
  again. The key was a sum of products of their offsets. Now each offset is mixed with
  its node first.
- Gap 520: pictures out of use now go after `set_image_unused_time` (10 s,
  2 s on a phone). `drop_unused_images` and `drop_decoded_images` drop
  decoded pixels at once. On a phone the budget is 1/64 of the device's
  memory, from 32 to 96 MiB (`rf_util::mem::physical_memory`).
- Gap 522: `remove_image` styled and laid out the whole page. So did a
  picture of a new size. Now only the nodes that show it are laid out. A
  node whose style uses it in a `url()` is styled again.

`crates/renderfi/tests/scroll_scale.rs` keeps this with counts. It makes a
feed of 40 cards and one of 320: in a scroll container, below a
transform, in a layer, and with the document as the scroller. Per scroll
frame, the nodes painted, the commands and the pictures that the image
cache placed must be the same for both. No node is styled or laid
out.

Not done:

- In the port's News one node is styled per scroll frame. The pointer of
  the bench stays at the middle of the screen, so `:hover` moves from card
  to card. The style pass then costs about 0.5 ms (4,700 nodes), most of it
  outside the cascade. That part is left to the work on the style system.
- The port makes the rows of its feed again in every frame (`make_parts`,
  because a status of its data layer changes in each frame). That is 7 ms
  of the 14 ms, in the port.
- With the window as the root, the parents of observed nodes are still
  listed once per pass (a few ns each). The lifted nodes of a layer are
  tested one by one (`lifted_far`, about 60 ns each).

### 16. A large ported page: small changes that styled the whole page (2026-12-03)

Commits: "Style: a small change on a large ported page no longer styles
the page again", "Scroll: the moves of a touch or touchpad gesture ...",
"Style: a rule that needs a name no node has is not tested", "Generated
content follows a counter that changed in an earlier round".

A port of a React app (the Litty app) has performance runs of its own.
Its News page is a feed of 4,700 nodes. Its sheets are those of the web
app, with rules for every screen. The runs showed frames of 160 to
230 ms where the user did a small thing. A drawer opened. Ten stories
landed. A page scrolled after the app wrote one value. In each of these
frames the whole page was styled again, up to three times.

The runs are the port's own: `cargo perf drawer`, `play`, `contest` and
`news`. The app runs headless at 393 x 852 with three device pixels per
pixel. It uses the mock backend and a frame clock of 120 Hz. Each frame
has its trace zones and its `FrameStats`. The runs were made in a copy
of the port that builds against this tree. They are not in this
repository.

"Before" is e4860549. The machine was loaded while the "now" runs were
made (load average 9 to 11). So the times of a whole run tell less than
the counts and the allocations. Those do not depend on the load.

The frame that was the slowest of each run:

| Run, frame | Before | Now |
|---|---|---|
| `drawer`: the drawer opens (4,648 nodes) | 233 ms. `ui.style` 209 ms in passes that styled 4,644, 4,641 and 4,644 nodes. 666,074 allocations | 15.5 ms. `ui.style` 6.7 ms. 50 nodes styled. 99,665 allocations |
| `news`: ten stories land (4,718 nodes) | 161 ms. `ui.style` 135 ms in two passes over all nodes. 475,434 allocations | 19.6 ms. `ui.style` 7.3 ms. 129 nodes styled. 82,235 allocations |
| `contest`: the contest opens (2,309 nodes) | 220 ms. `ui.style` 186 ms. The page was styled three times (2,298, 2,306 and 2,181 nodes). 680,835 allocations | 32 ms. `ui.style` 20 ms. The new nodes are styled once. 162,493 allocations |
| `play`: a scroll frame after an app write (2,024 nodes) | 42 ms. `ui.style` 38 ms. 2,022 nodes styled. 147,124 allocations | 12.7 ms. `ui.style` 7.9 ms. 70 nodes styled. 44,005 allocations |

The runs as a whole. The frame time is the work of the UI thread without
the CPU raster.

| Run | Before: median, 95%, worst (ms) | Now | `ui.style` of all frames, before and now (ms) |
|---|---|---|---|
| `drawer` (360 frames) | 3.47, 4.21, 232.7 | 3.88, 4.93, 15.5 | 387, 198 |
| `play` (176 frames) | 2.43, 3.88, 42.4 | 2.76, 4.88, 12.7 | 75, 42 |
| `contest` (643 frames) | 2.68, 4.48, 220.4 | 2.36, 3.38, 32.1 | 616, 333 |
| `news` (1,493 frames) | 4.29, 6.46, 160.9 | 4.46, 6.56, 19.6 | 1,089, 911 |

The medians follow the load of the machine more than the change: most
frames of a run style one node. An earlier run of the same code on a
quieter machine gave a median of 1.98 ms for `play`.

With the work of section 15 merged in, the same four runs give these
medians, 95% values and worst frames: `drawer` 2.01, 2.80 and 12.6 ms,
`play` 1.51, 2.33 and 7.1 ms, `contest` 1.43, 2.39 and 29.6 ms, `news`
2.38, 3.57 and 19.5 ms. `ui.style` of all frames is 80, 33, 236 and
315 ms.

One scroll event on News took 0.29 ms of input before and takes 0.014 ms
now.

`crates/renderfi/tests/drawer_budget.rs` keeps it, with counts. The page
is a feed of 150 stories in the HTML preset (3,324 nodes). Its sheets
have the same kinds of rules.

- The drawer opens with 43 nodes styled and closes with 5.
- Ten new stories style 223 nodes (22 a story).
- An icon that arrives under a new name styles the 300 nodes that asked
  for it. It matches no selector.

Each case compares the page with the same page made from nothing.
`invalidation_tests::one_update_has_one_style_pass` counts the style
passes of an update.

What was found, and what was done:

- **A picture under a new name styled and laid out every node** (old).
  `Ui::add_vector` and `Ui::store_image` called
  `FrameState::invalidate`, because the natural size of a picture can
  change a layout. A drawer has icons the page did not show yet. Their
  SVG files load in the update that first lays the drawer out. So that
  update styled all nodes once more. The contest's first frame did it
  twice: once for file icons, once for `data:` URLs. Now the frame keeps
  which nodes asked for a name and did not get a picture
  (`FrameState::waiting`). The name can be a `src`, an `icon`, a
  `placeholder` or a `url()` of a style. When the picture arrives, only
  these nodes get their own style again, with the rules they matched,
  and a layout (`FrameState::picture_arrived`). A picture that replaces
  another one of the same name still styles every node. The file of an
  icon that several new nodes show was read and parsed once for each of
  them. Now it is read once.
- **A rule for `::before` or `::after` was "not followed"** (old). A
  change left of such a rule restyled the element, its subtree and the
  later siblings with their subtrees. The port has
  `html:has(.sheet-backdrop:not(.sheet-backdrop--leaving)) .chrome--global::before`.
  A drawer that came or went restyled the subtree of `html`. A hover on
  `.btn:hover::before` did the same below the button. Now the rule is
  followed as any other rule. The generated nodes of the elements it
  marks are matched again (`Invalidation::generated`).
- **All rules with `:first-child`, `:nth-child()`, `+` or `~` were one
  set** (old). After a child list change the frame asked what the rules
  with a `+` or `~` can restyle. The answer was the union over all
  sheets. `.pinned > * + *` means any next sibling.
  `.chrome-bare ~ .phone-body .sheet-backdrop` means a class far below a
  later sibling. Together they gave "any node at any depth below any
  later sibling". A child of a `<show>` or a `<repeat>` that came or
  went also restyled every child the parent shows, with its subtree. The
  drawer is in a `<show>` next to the page. Now each compound is kept
  apart (`PlaceRule` and `SiblingRule` in rf-markup).
  - A place rule has the selector up to its compound.
    `.np-reel .np-post-page:first-child` asks only children that are a
    `.np-post-page` below a `.np-reel`.
  - A sibling rule has the element left of the combinator. If the child
    that came or went cannot be that element, a `~` restyles nothing.
  - A child that became first or last restyles what the rule reaches
    from it, not its subtree.
  - After a child of a `<show>` went, the children before the `<show>`
    keep their places.
- **`html.sheet-open { overflow: hidden }` matched the page again**
  (old). If the root has no overflow of its own, the overflow of `body`
  goes to the root (`canvas_style`). If the root gets one, `body` has
  its overflow back. Each time, `body` was put on the list of nodes to
  match again with all below. Now it gets its own style only, from the
  rules it matched.
- **A node with `font: inherit` was matched without the ancestor
  filter** (new with section 14). Such a node can be styled again with
  no change that a selector sees. It now makes its sheet from the rules
  it matched. An icon arrived for 255 buttons of the feed, and their
  styles took 20 ms that way.
- **`:has(.x)` walked the page for every test** (old). The port has
  `:root:has(.pillnav)`, `html:has(.bottomnav-shell)` and
  `.screen-scroll :has(.empty-wrap--page)`. Each test walked all nodes
  below the element: 0.5 ms on the root. The last rule is tried on every
  node. Now the style pass knows which tags, ids, classes and attributes
  the tree has (`NamesInUse`). It uses two bits a name. The first
  `:has()` that asks makes it. A change of the tree drops it. A `:has()`
  whose argument needs a name that no node has is false with no walk
  (`Element::document_may_have`). The walk that is left is one loop over
  the nodes (`Element::any_below`), not a walk with `first_child` and
  `next_sibling`.
- **Most rules of a large app are for other screens.** A rule can need a
  name that no node of the page has: `.offline-banner svg`,
  `html[data-preview] body *`, `.rail--arrive ~ :not(.slot)`. Such a
  rule was tried on each `svg` and each `*`. Now each rule is asked once
  per tree whether the names it needs are there (`Entry::needs`,
  `Element::rule_states`). A rule that cannot match is passed over.
- **Nodes that ask for their style once more were styled in a second
  round of the update** (old). An anonymous text that got a box does
  this, and the children of a node that lays them out another way. Each
  round was a style pass, a layout and a text pass. Now these nodes are
  styled in the same pass (`STYLE_ROUNDS`). One update has one style
  pass and one layout for them. A container query still needs the sizes
  of the layout before it can style again.
- **The content of a `::before` did not follow a counter that changed in
  an earlier round of the update** (old, found by the random tests). A
  walk of the counters lists the nodes whose counters or quote depth
  changed. A list marker that changes makes the update run again, with a
  new walk and a new list, before the generated content is looked at. So
  the first list was lost. The rules for `::before` restyled so much
  that nobody saw it. The list for the generated content is kept now
  until it is used (`Counters::for_generated`).
- **A scroll event did a hit test of the page** (old). A touch or
  touchpad gesture can hold a scroll container. Its moves now start from
  the node the gesture began on (`Physics::latched_from`). The zone
  `widgets.input` that showed this cost is around the core's
  `Ui::input`. rf-widgets itself does nothing for a scroll event.

Not done:

- `Ui::update` still calls itself after the phases that need the layout.
  These are the pictures that new nodes ask for, the `::before` and
  `::after` nodes of the styled nodes, and a focus scope that opened.
  Each of these styles only what changed. For the drawer that opens,
  that is 6, 18 and 14 nodes.
- A `:has()` on the root whose argument is there walks until it finds
  it. On the loaded machine that was 0.5 ms for each such rule in a pass
  that matches the root. The port has three rules with
  `html:has(.bottomnav-shell)`.
- The cost of a full style of a page (the first build of News, a theme
  switch) was not measured apart. Matching is most of it. The rules for
  other screens are passed over now, so it is less than before.
- A node with custom properties of its own still copies the map of its
  parent's variables (section 14).
- The random tests with 1,500 cases fail on master and on this branch,
  at other cases: the box of a piece inside a text differs between an
  update and a full layout. The styles are the same. This is the fault
  that section 11 names. With the default 150 cases and the seeds 1 to
  8, this branch fails nowhere that master does not.
- A frame that styles one node and lays out nothing did work for all
  nodes after the style walk. It was counted in the zone `ui.style`
  (0.5 ms of 0.7 ms in a scroll frame of News). Section 15 has that
  work: the layers are no longer made again for each styled node.

### 17. The GPU's work for a ported app: passes, pages, pictures, kept layers (2026-12-03)

Commits: "GPU: small layers that are not kept share sheets", "GPU: of a
large layer inside a transform only the part that can show is drawn",
"GPU: the glyphs and paths of a screen stay in one atlas page", "GPU:
pictures in small tiles and small pages", "CPU renderer: the picture of
a box shadow with a radius per corner or a cut is made from its
borders".

The port's runs (section 16) count the work of a GPU for each frame.
They use `rf_render::gpu::FrameCounter`: the GPU builder with no GPU.
The screen is 393 x 852 logical pixels with three device pixels per
pixel. The counts showed six things. Each is a commit. The changes of
the drawing have a switch that draws the old way. For each of them a
shared GPU test draws both ways on a real GPU and compares every pixel.

The runs were made in a copy of the port that builds against this tree.
"Before" is 7316fc93.

| Run | Number | Before | Now |
|---|---|---|---|
| `shows` | render passes a frame, median / most | 133 / 144 | 4 / 15 |
| `season` | render passes a frame, median / most | 42 / 61 | 19 / 37 |
| `season` | draw calls, median / 95% / most | 149 / 200 / 201 | 78 / 97 / 114 |
| `inbox` on `low` | draw calls of a full frame | 101 | 11 |
| `contest` | kept layers at most | 268 MB | 20 MB |
| `contest` | render passes at most | 17 | 10 |
| `shelf` | kept layers at most | 19.4 MB | 10.0 MB |
| `scale-200` | bytes uploaded in the run | 8.2 GB | 3.3 GB |
| `scale-200` | frames that upload more than 8 MB | 724 | 273 (with an upload budget: 0) |
| `scale-200` on `low` | picture pages at most / the budget in use | 100.7 / 50 MB | 71.3 / 72 MB |
| `shelf` (CPU renderer) | `cpu.shadow` a frame | 87 ms | 25 ms |
| every run with few pictures | picture pages | 16.8 MB | 4.2 MB |

#### Small layers share sheets

The faces of the Shows page are an SVG. Each eye is a clip path around
the pupil, and a white under a mask with a hole. Each of these is a
layer of about 20 x 20 pixels, some inside others. Each layer had a pool
texture and a render pass for its content, and one more for its mask.
A phone's GPU loads and stores its tiles for each pass.

Now a small layer that is not kept is drawn into a part of a **sheet**.
A sheet is a pool texture of 1024 pixels across. All small layers of one
depth of nesting share it, and all of them are one pass. A layer's
content reads the layers inside it. A pass cannot read the texture it
draws into. So there is a sheet for each depth. The small layers of a
frame take as many passes as they are nested deep, whatever their
number.

- Which layers: no cache key (or one that is not kept), no blend mode, no
  filter but one colour matrix, at most 512 pixels wide and high.
- The pixels are the same to the bit. The instances of a layer in a
  sheet are the ones it has in a texture of its own. The clip entry of
  its content says where its part is (`Clip::cut`, the last two
  numbers). The vertex shader adds that to the position. The fragment
  shader takes it off the pixel it works with. The place is whole
  pixels, so every number the shaders work with is the same. The
  instance that reads a part adds the part's place to the texel it
  reads, as a whole number.
- The shaders have one more number that goes from the vertex shader to
  the fragment shader. The plain pages (feed, text, settings, opacity)
  take the same GPU time with the old and the new shaders, within the
  noise of the machine.
- `Builder::set_layer_sheets(false)` or `RF_GPU_SHEETS=0` gives every
  layer its own texture again. The shared GPU test
  `sheets_are_the_same_picture` draws four pages both ways at three
  scales. The pages: faces, small layers of every kind, layers in
  transforms and around backdrops and blend modes, and more layers than
  a sheet holds.
- More layers than the 256 pool textures lost their effect before. In
  sheets they have room.

`frame_costs` has a page of 90 faces. The numbers are from a Radeon
8060S with Vulkan, at 1170 x 2532 pixels, both ways in turns in one
process:

| faces, scroll | a texture for each layer | sheets |
|---|---|---|
| render passes | 337 | 4 |
| pipeline binds | 379 | 213 |
| record | 478 µs | 59 µs |
| frame (CPU) | 1806 µs | 553 µs |
| GPU time | 1110 µs | 297 µs |

The draw calls stay (441). The content of a layer is a draw call, and
the instance that puts it down is one more. The instances of different
layers are not next to each other in the instance buffer, so they do
not join.

Season still has 19 passes a frame. They are layers with a cache key
that are larger than 512 pixels and change while the page scrolls. One
is a header of 1179 x 285 pixels under a mask. The clip cuts it, so its
size changes with every step of the scroll.

#### Large layers, and layers that change in every frame

The contest's intro has a burst of light that turns and fades behind the
page. It is 2900 x 4200 logical pixels. Inside a transform a layer's
picture is not cut to the clip. So at three pixels per pixel this layer
was a picture of 8192 x 8192 pixels: 256 MB, all of the layer budget.
Every other kept layer went to make room. Its content changed in every
frame, so all 67 million pixels were drawn again in every frame. And
the part past 8192 pixels did not show: the lower part of the screen
had no light.

- **Only the part that can show.** This is for a layer whose whole
  picture has more than twice the pixels of the frame. It must be inside
  a transform without perspective, and have no filter pass. Such a
  layer gets a picture of the target's box seen through the transform.
  The box grows in steps of 256 pixels from the layer's corner. So a
  kept picture is used again while the transform moves a little. The
  content is placed as for the whole picture and moved by whole pixels,
  as in a sheet. The reader takes the part's place off the texel. So
  the pixels that show are the same to the bit. The shared GPU test
  `a_part_of_a_large_layer_is_the_same_picture` draws 12 pages both ways
  (`Builder::set_layer_parts`, `RF_GPU_LAYER_PARTS=0`).
- **A layer that changes in every frame is not kept.** This is for a
  layer with a cache key whose version or size was another one in three
  frames in a row. It is drawn like a layer without a key. It takes no
  room in the budget, and a small one goes into a sheet. The first frame
  that brings it unchanged keeps it again.

Not done: a kept layer without a transform is cut to the clip. Its size
changes with every step while it scrolls in or out of the view, and
each step draws it again. Season has such a header.

#### One page of glyphs and paths

A draw call reads one atlas page of coverage and one of color. On `low`
the inbox was 101 draw calls where `normal` had 11. The glyphs of its
text were in two pages of coverage, and every change from one page to
the other ended a draw call. The atlas budget of `low` (24 MB) made the
atlas start over once. After that the atlas sat at the budget to the
byte, with two pages of coverage, for good. `normal` had the same by
chance on other pages: Season was 149 draw calls.

- A page of kept sprites that is full grows. Its side doubles, up to
  twice the page size (2048 to 4096). The regions stay where they are,
  and the texture is made new. It grows while glyphs and paths stay
  inside the atlas budget. Only then a second page comes.
- A page of kept color sprites starts with half the side. It took 16 MB
  from the first emoji on. Now it takes 4 MB.
- Sometimes a second page is made after all. Then the glyphs and paths
  are started over, and the next frame draws its sprites into one page.
  This comes every 600 frames at most. It does not come for a screen
  that needs two pages by itself.
- The atlas budget of `low` is 40 MB: a page of coverage that grew
  (16 MB), a page of color (16 MB) and a page of sprites that live for
  one frame.
- An upload was the box around all texels of a page that changed. Two
  sprites far apart in a page of 4096 x 4096 made that 16 MB. A page
  now keeps the regions that were written, up to 32 of them. Regions
  next to each other in a row are one. Each region is uploaded alone.

#### Pictures

What the counts showed, and what the code did:

1. **A page held one photo.** A picture was one tile, in a page of 2048
   x 2048 (16.8 MB). A photo as wide as the screen (1179 pixels) never
   shares a row of the page with a second one. Photos of 1179 x 663
   were three in a page, taller ones one. The budget of 134 MB held 8
   to 24 photos.
2. **A small picture in a large box was kept as large as the box.** The
   port shows a stand-in of 32 x 57 pixels in the box of a photo. Then
   the photo comes in three sizes as they load: 240, 480 and 960 pixels
   wide. Each was scaled to the box on the CPU and kept as 9.8 to
   13.8 MB of atlas. So a card cost four uploads of that size, and
   `scale-200` made 543 pictures for 200 cards.
3. **A picture that got new pixels was uploaded twice.** An image whose
   version changed went through the pages of one-frame sprites first,
   all of it in one upload. The next frame put it into the kept pages.
   That is right for a video. A photo that was decoded again is not one
   (it scrolled away and came back).
4. **A new picture was scaled and uploaded in one frame**: 8 to 14 MB,
   in 724 frames of `scale-200`.

What changed:

- **Tiles.** A large picture is cut into tiles of at most 510 x 254
  pixels, each with the texels of its neighbors. Two tiles fill a row of
  a page, and all rows have one height, so pictures of any size fill
  the pages. A page of pictures is 1024 x 1024 (4 MB). So a smaller
  piece is cleared for new pictures, and a smaller piece is uploaded at
  once. Twelve photos of 1179 x 663 take 10 pages (42 MB). They took 4
  pages of 16.8 MB (67 MB). The tiles of a picture are drawn page by
  page: a picture is a draw call for each page it is in. `scale-200`
  had 2 to 4 draw calls a frame, and has 6 to 12 now. On the pixel grid
  a tile is copied texel for pixel. Through a transform the tiles are
  filtered across their shared edges. The shared GPU test
  `pictures_in_tiles_are_the_same_picture` compares both ways to the bit
  (`Builder::set_picture_tiles`, `RF_GPU_PICTURE_TILES=0`).
- **A small picture in a large box stays small.** This is for a picture
  shown at twice its size or more, in a box of more than 1 MB. It is
  kept at its own size, with its edge texels once more around it. A
  group of its own stretches it, with the filter that the scale on the
  CPU has. This is the one change here that is not the same to the bit:
  the picture is rounded once less. The shared GPU test is
  `a_stretched_picture_is_the_scaled_picture`. It finds a difference of
  one step of 255 at most, and of two steps in 2 pixels of 8 million.
  The switch is `Builder::set_stretched_pictures`
  (`RF_GPU_STRETCH_PICTURES=0`).
- **A picture that changed once is a still picture.** An image that got
  new pixels after it stayed the same for more than 30 frames is kept
  at once.
- **In parts.** This needs an upload budget (a window: rf-app sets
  2 ms). A still picture of more than 1 MB is then made over some
  frames, a row of tiles after the other. A frame makes at most 2 MB,
  and always one row. Until the picture is whole, another copy is drawn
  in its place. The first choice is a kept copy of the picture at
  another size. The second is the picture its place showed before (the
  stand-in). The third is a copy an eighth of the size, made at once.
  The whole picture is the one that a build without a budget makes:
  `a_picture_in_parts_ends_as_the_same_picture`.
- **Room for the pictures near the view.** A page that this frame or
  the frame before drew from is never cleared. So the pictures near the
  view take their room whatever the budget is. A smaller budget only
  makes every new picture look for a page to clear. The budget of a
  profile is now at least six times the bytes of the target (72 MB for
  1179 x 2556). A budget that the app sets is taken as it is.
- A page that is cleared takes its pictures with it. Other pages then
  hold tiles of pictures that are gone. A page with only such tiles is
  free at once.

The port's runs have no upload budget: they count like an offscreen
render. The last column is the same run with the budget of a window
(2 ms, a switch in the copy of the port).

| `scale-200` (200 cards, down and back) | Before | Now | Now, with the upload budget |
|---|---|---|---|
| bytes uploaded in the run | 8.2 GB | 3.3 GB | 3.4 GB |
| most bytes uploaded in a frame | 17.7 MB | 13.8 MB | 2.7 MB |
| frames that upload more than 4 MB | 724 | 273 | 0 |
| pictures made / made again | 543 / 181 | 542 / 177 | 544 / 177 |
| frames with another copy in a picture's place | 0 | 0 | 1114 |
| draw calls a frame, median / 95% / most | 2 / 3 / 4 | 6 / 9 / 12 | 6 / 9 / 12 |

| `news` | Before | Now | Now, with the upload budget |
|---|---|---|---|
| bytes uploaded in the run | 603 MB | 397 MB | 402 MB |
| most bytes uploaded in a frame | 8.3 MB | 8.4 MB | 5.0 MB |
| frames that upload more than 4 MB | 43 | 30 | 1 |
| pictures made / made again | 79 / 33 | 79 / 27 | 79 / 29 |

| `low` | Before | Now |
|---|---|---|
| `scale-200`: picture pages at most / the budget in use | 100.7 / 50 MB | 71.3 / 72 MB |
| `scale-10`: picture pages at most / the budget in use | 83.9 / 50 MB | 71.3 / 72 MB |
| the pages that the pictures near the view need | 100.7 MB | 58.7 MB (67.1 MB with pictures made in parts) |
| `news`: pictures made again | 37 of 79 | 36 of 79 |

A scroll through 200 photos and back still makes the pictures of the
way back again (177 of 542). 200 photos are 2 GB at this size,
and no budget of a phone holds them. The change is in the cost of
"again".

Not done: the pages are cleared in the order in which they were drawn
last. The builder sees only the pictures that are drawn, because a UI
leaves out everything that is out of sight. In a scroll the picture
drawn least recently is the one farthest away. So a distance from the
view gives the same order. One more thing costs room. The tiles of a
picture share pages with the tiles of other pictures, and a page with
one tile of a picture in view stays. That is why 30 MB of pictures in
view hold up to 59 MB of pages. With pictures that are made in parts
they hold up to 67 MB.

#### `low`

- The atlas budget is 40 MB (above).
- The pictures near the view: `scale-200` on `low` held 100.7 MB of
  picture pages against a budget of 50 MB. In tiles, with stand-ins
  kept small, the pictures near the view take 58.7 MB of pages. They
  take 67.1 MB while pictures are made in parts. Both were measured
  with a smaller budget. The budget in use is now 72 MB (six screens),
  and the pages stay inside it: 71.3 MB at most, 71.3 MB with
  the upload budget of a window. So `picture_density` stays off on
  `low`. The pictures near
  the view fit without it. And it costs GPU time in every frame: the
  shader for transforms draws every pixel of a stretched photo.
- The other counts of `low` are those of `normal` now. Season differs
  by the order of the runs: the atlas holds the sprites of the screens
  shown before.

#### The CPU renderer: box shadows with a radius per corner or a cut

The mobile GPU pass made the picture of a plain shadow from its border.
Three kinds of box shadow still worked out the formula for every pixel,
and the cut's coverage too: a shadow with a radius per corner, a shadow
that is cut out under a box one can see through, and an inset shadow.
`styled::box_shadow_alphas` gives the same numbers to the bit:

- The rows between the corners and the blur of the top and bottom edges
  are one row, copied. The cut must be the same in them.
- Far inside the left and right edges the shadow of a row is one value.
- The cut's coverage is exactly 0 outside its box, and exactly 1 inside
  it between its corners. Between the columns of its corners it is one
  number for a row.

A test compares it with the formula at every pixel of eleven shadows.

| picture of a box shadow | each pixel | now |
|---|---|---|
| a card one can see through, 1100 x 900 px, blur 24 | 48.2 ms | 4.8 ms |
| a book cover of 240 x 340 px, blur 18, a radius per corner | 4.1 ms | 1.5 ms |
| an inset shadow of 600 x 400 px, blur 30 | 9.4 ms | 1.3 ms |
| a small box with a wide blur (80 x 80 px, blur 60) | 2.3 ms | 2.3 ms |

The port's `shelf` run: `cpu.shadow` 87 ms a frame to 25 ms, the raster
160 ms to 111 ms. The books move and grow in every frame, so every
frame makes their shadows new. The rest of the cost is the rows within
three sigma of the top and bottom edges: there every pixel is the
formula. A blur of 24 px at three pixels per pixel is 216 such rows for
each book.

#### Found on the way, not done

- **SVG filters have no cache key.** The drawer of the port has 27
  passes in every frame. They are five layers with a blur or a drop
  shadow. They come from SVG pictures: `rf-render/src/svg.rs` makes a
  layer for a group with a filter, without a key. So each is drawn and
  filtered again in every frame, also in a frame that changes nothing.
- **A kept layer without a transform is cut to the clip** (above).
- The draw calls of a page of small layers (above).

### 18. A ported page that scrolls: what a scroll frame still did (2026-12-03)

The Litty port's `cargo perf` runs (section 16) showed five more costs.
The runs were made in a copy of the port that builds against this
tree: 393 x 852 at 3 device pixels per pixel, the mock backend, a
finger that drags the page 30 px a frame at 120 Hz. "Before" is
7316fc93. The machine was loaded (load average 5 to 15), so the
counts say more than the times.

| What | Before | Now |
|---|---|---|
| News: scroll frames that the app did not write and that styled a node | 1,184 of 1,637 | 132 of 1,577 (the "On air" pulse while it is in view) |
| News: `ui.style` of such a frame (mean) | 0.17 ms | 0.06 ms |
| News: `widgets.input` per scroll event (median) | 0.437 ms | 0.004 ms |
| News: a press of the finger (hit test, mean) | 1 to 1.4 ms | 0.3 to 0.7 ms |
| News: the frame where ten stories land, `ui.update` | 19.6 ms | 15.0 ms |
| News: that frame, `ui.style` | 8.4 ms | 6.0 ms |
| scale-10 and scale-200: `ui.observe` (mean) | 0.026 and 0.051 ms | 0.022 and 0.022 ms |
| scale-10 and scale-200: `ui.text` (mean) | 0.008 and 0.039 ms | 0.008 and 0.010 ms |

The News run "now" has the port's newer code, which builds only the
new rows of its feed.

What was found, and what was done (in `crates/renderfi/src/`):

- **A pulse that no one sees was styled in every frame.** The port's
  News has an "On air" chip at the top of the feed with
  `animation: livePulse 1.2s infinite` on its `::before`. A moving node
  that cannot be seen sleeps (section 7), but this one never did:
  - `FrameState::spaces` stays true once any node was `preserve-3d` (the
    Play page has a shelf of books in 3D). It turned off the test for
    every node, everywhere. Now only a 3D space on the node's own way up
    stops it (`clip_of` already stops at a transform). The hit test and
    the intersection observers had the same test.
  - `clip_of` stopped at a box with a `z-index`, an opacity below 1 or
    any effect. Such a box is drawn at its layout place, inside the clips
    above it, as the display list draws it (`lifted_far`). Opacity, a
    mask, a clip path, a blend and a backdrop draw nothing outside the
    boxes. Now only a transform, a motion, a filter and a fixed or sticky
    box stop it.
- **Keyframes that keep their end were styled in every pass.**
  `Animator::active` holds a node whose animation ended with `both` or
  `forwards`, and every pass styled it. The goodies page has a prize that
  rose in this way. Now a pass styles what moves (`Animator::moves`), and
  once more what moved in the pass before, so it shows its end. A node
  that wakes is styled once. A tool that moves the animation clock
  (`seek_animations`) styles them all. The shows and goodies runs still
  style one node per scroll frame: an infinite pulse (`shwHalo`,
  `lgFloat`) that is in view. That is the work of the animation.
- **A finger that scrolls did a hit test of the page for each move.**
  With a touch the drag scroll owns the press, and the moves only move
  the content. Now such a move does no hit test and leaves the hover where
  the finger came down, as a phone's browser does. The hit test of a
  press skips far subtrees again. It did not with a 3D box anywhere. It
  also no longer walks from a layer down to every lifted node. The hit
  test keeps the nodes outside a clip or far from the point (`HitDead`).
  It passes the lifted nodes below them.
- **The observers listed every parent in each frame.** The parents with
  a node in view are kept from pass to pass (`Intersect::hot`). Each pass
  also put every observed node back into its map. The maps now go back
  whole. The nodes are filed under their parents again only after a
  change of the tree. `near_nodes` looks at the children of a long list
  32 at a time (`NEAR_GROUPED`).
- **A layout placed every absolute node of a web page again.** The
  `<pic>` of each card is absolute with an inset. After any layout (a
  picture that landed), `place_in_containing_blocks` placed all of them.
  Now only those with a box laid out or moved on their way up to their
  containing block. The layers were also made again after every layout.
  When a node on `lift_path` was laid out, moved or styled, they are made
  again now; else not.
- **The rules for the shapes inside an icon were all tested.** For each
  element of each new icon, every rule for SVG shapes was tested, most of
  them for other screens. Some rules need a name that is not on the page
  (`NamesInUse`) and not in the picture. Such a rule is passed over now
  (`StyleIndex::shape_declarations` takes `may_have`). For the landing of
  ten stories: 1.5 ms to 0.46 ms.

New API: `Ui::keep_image(src)` and `Ui::release_image(src)` (C:
`rfKeepImage`, `rfReleaseImage`). The port warms a picture for a box that
comes later and holds it. The time out of use (2 s on a phone) dropped
it, and the port warmed it again every 2 s. A kept picture is not dropped
by the time out of use. Over the budget it goes last, with a line in the
log. `Ui::scroll_version()` grows with each new scroll offset, so app
code that follows where the content is compares one number per frame.

Tests: `tests/unseen.rs` (`a_scroll_frame_styles_no_resting_or_hidden_animation`),
`touch_tests.rs` (`a_finger_that_scrolls_does_no_hit_test_per_move`),
`scroll_tests.rs` (`the_scroll_version_follows_every_scroll_and_nothing_else`),
`tests/image_cache.rs` (`a_kept_picture_stays_until_it_is_released`).

Not done:

- The landing of a page of new rows is still 15 ms in the mock (18 to
  73 ms on the real News). Section 19 takes this on. These are the parts
  of that frame:
  - Matching the new nodes against the app's rules: 3.3 ms. A node that
    the match memo does not know takes 13 µs. That is 40 % of the new
    nodes, because rows differ in attributes that rules read.
  - `lift_positioned` 0.9 ms and `build_layers` 0.5 ms. Both walk every
    positioned or lifted node after a change of the tree.
  - The markup of the rows (`ui.signals`): 1.2 ms.
  - A second update for the `::before` and `::after` of the new nodes:
    1.7 ms.
- A hit test of a press still takes one step for each lifted node of a
  layer (a badge on each card).
- A transform animation never sleeps, because its motion can bring it
  into view. The bounds of its keyframes are not worked out.

### 19. A page of new rows that lands in a feed (2026-12-03)

Gap 523 of the Litty port. A page of its News feed lands as one
`splice_list` at the end of the list: 20 rows of 172 fields, about 100
nodes per row, no other write. Section 18 left that frame at 15 ms in
the mock for ten rows. The port then made a probe of it for renderfi
alone: `probes/feed-splice` in the port's repository. It has the real
markup of News, its parts, fonts, icons and stylesheets, and four
recorded passes. Each pass is run in a new `Ui`: 393 x 852, the state
before the pass, 60 frames to settle, then the frame of the pass with
the trace zones.

    cargo run --release --example feed_splice -- --runs 9 --tree

The probe was run in a copy that builds against this tree. "Before" is
c43de2ae. The times are the median of 9 runs of `ui.update` (all
updates of the frame), on a Ryzen desktop. The machine did other builds
at times; the runs of one table were made one after the other.

| Pass | Before | Now |
|---|---|---|
| 0: 20 rows land in an empty feed (1,947 nodes after) | 40.6 ms | 13.3 ms |
| 1: 20 rows land after 20 (4,010 nodes after) | 35.9 ms | 11.3 ms |
| 2: 6 rows land after 40 | 15.0 ms | 4.2 ms |
| 3: 1 row lands after 46 (4,659 nodes after) | 6.6 ms | 2.2 ms |

The parts of pass 1:

| Zone | Before | Now |
|---|---|---|
| `app.calls` (the `splice_list`) | 1.4 ms | 1.4 ms |
| `ui.signals` (the markup of the rows) | 6.6 ms | 2.2 ms |
| the generated nodes of the new rows, before the styles | - | 0.4 ms |
| `ui.style` | 19.6 ms (18.3 and 2.8 in two updates) | 5.1 ms |
| `ui.layout` | 1.9 ms | 1.6 ms |
| `ui.text` | 2.6 ms | 1.6 ms |
| `ui.after` | 5.1 ms (a second update in it: 4.0 ms) | 0.1 ms |

The goal was 20 rows well under 8.3 ms. That is not reached: 11.3 ms.
One row is 2.2 ms, and each more row about 0.5 ms.

How the time was found: the probe got a sampler (a thread that sends a
signal to the UI thread 25,000 times a second; the handler walks the
frame pointers). The zones alone said "ui.style", not what in it. The
allocations were counted per call site in the same way, for a landing
after 12 and after 96 rows: the sites whose counts grow with the list
are the work that is not the new rows'.

What was found, one commit each, with `ui.update` of pass 1 after it:

| What | Pass 1 | Pass 3 |
|---|---|---|
| Before | 35.9 ms | 6.6 ms |
| A node without a class asked every class of the sheets | 29.4 ms | 5.2 ms |
| New nodes were asked what their own children changed | 24.3 ms | 5.1 ms |
| Each `<show>` of each row copied its markup | 20.5 ms | 4.7 ms |
| A `style` attribute with a shorthand made an error text | 20.1 ms | 4.6 ms |
| The lifted boxes were found again from all positioned nodes | 19.0 ms | 3.2 ms |
| The names in use were found again with a walk over the page | 18.6 ms | 2.9 ms |
| The generated nodes came after the update, with a second update | 14.6 ms | 2.4 ms |
| A label made each row a kind of its own for the match memo | 13.2 ms | 2.4 ms |
| A card with a color of its own made its sheets again | 12.5 ms | 2.3 ms |
| The tables of atoms and types used the slow hash | 12.1 ms | 2.2 ms |
| A button with `font: inherit` made its sheet again | 11.3 ms | 2.2 ms |
| A reset for `*::before` was asked for every new node | 11.2 ms | 2.1 ms |

- **A node without a class.** `Index::collect_buckets` looks up the
  rules by the classes of the node. For a node without a `class` it went
  through every class of the sheets and asked `has_class` (the fallback
  for an element type that does not list its classes), in the stable and
  in the volatile rules. With the sheets of a whole app that was most of
  the time of such a node. `::before` and `::after` rules had the same.
- **New nodes.** Every new node with children was in the list of nodes
  whose child list changed. For each, the rules for places and siblings
  were looked up, and each `:has()` rule that counts children walked up
  the tree from it (120 rules times 1,000 nodes). A node that no update
  has styled is matched whole with all below it; the first old node
  above it does the rest, as for any child that came. That node asks the
  new nodes which `:has()` arguments they fit: alike nodes (tag, id,
  classes, set properties) once. A `:has(+ a)` rule asks the children
  before a new one as far as it reaches, not all children of the list.
- **Markup copies.** A template (`<repeat>`, `<show>`) keeps a small
  document of its own nodes (`Document::subtrees`), so that it does not
  hold on to a big one. A row of News is large (its parts that are not
  shown), and each of its 60 `<show>` made that copy again for every
  row. The copies are kept now, by the document they came from
  (`TemplateParts`), and a template inside a small document shares it.
  `Ui::add_show` also looked through all shows for nodes that are gone,
  for each new show: now when the map has doubled.
- **An error that was dropped.** `inset: 0px` in a `style` attribute:
  the type has no property `inset`, the error for that was made with its
  suggestions (the edit distance to every property name), and then the
  name was found as a shorthand.
- **Lifted boxes.** After any change of the tree `lift_positioned` put
  all positioned nodes in tree order (the place of a node among its
  siblings by a search at each level: rows times positioned nodes) and
  looked at the children of all their parents. Now it looks at the boxes
  with a change. In tests it also works the set out from all boxes and
  compares; the random tests found two cases that way (a root and a
  lifted node with `display: contents`). `tree_order` is one walk down
  from the root.
- **Names in use.** `NamesInUse` was dropped after every change of the
  tree and made again with a walk over all nodes. New names join it now.
- **One update.** The `::before` and `::after` nodes of the nodes an
  update styled were made after it, and the whole update ran again for
  them. `Ui::early_generated` makes them for new nodes before the
  styles, when the content is text. The look after the update has the
  last word; it passes over the new nodes when no `::before` or
  `::after` rule is in an `@container` or reads a variable.
- **The match memo.** The key of a node had the whole value of every
  attribute that a selector reads. `[aria-label]` in the sheets made the
  button of each story (its label is the title) a kind of its own, with
  all below it: 448 of 1,903 new nodes were matched rule by rule. The
  key now has what the selectors can tell: one of the values they
  compare with, or "set to another value".
- **Sheets.** The sheet of a node (the cascade of its rules) is shared by
  alike nodes under the same parent variables. A card sets the color of
  its show as a variable, so the nodes in each card made theirs again.
  A sheet that reads no variable, or the same values, is found under
  other variables now. A sheet with `inherit` was never shared: now by
  the nodes that read the same values above. 316 sheets were made for
  the 20 rows before, of 1,903 nodes.

Does the cost of a row grow with the list? It did. The counts of
`src/feed_landing_tests.rs` (five rows land after 12 rows and after 96;
a page with 600 rules of other screens and 120 `:has()` rules) are the
same for both now, and each has a limit per new node:

| Five rows, 393 nodes | Before | Now |
|---|---|---|
| Rounds of style and layout | 2 | 1 |
| Rules asked per new node (`Totals::rule_tests`) | 628 (first version of the page) | 19 |
| Nodes read for the names in use | all nodes of the page | 394 |
| Nodes the match memo knew | 245 of 393 | 301 of 393 |
| Sheets made | 82 | 8 |
| Allocations of the frame, after 12 rows | 17,935 (45.6 per node) | 10,269 (26.1 per node) |
| Allocations of the frame, after 96 rows | 22,590 | 10,210 |

(`tests/feed_landing.rs` counts the allocations. Each number of
"Before" is from the commit before the one that changed it; the page of
the test grew with the commits.)

The real app took 1.6 to 2 times the probe's time for the same passes
(61 to 73 ms against 36 ms). The app was not run here, so this is what
the code says, not a measurement: the costs above that grew with the
page are the ones that differ between a page cut down to the feed and
the whole app. The `:has()` walks, the names in use, the lifted boxes
and the map of shows cost per node, show or positioned box of the
whole page, and the classes loop per class in all sheets. They are
gone or cost the new nodes now. The run of the port will tell what is
left of the difference.

Not done:

- 20 rows are 11.3 ms, not under 8.3 ms. What is left is spread: the
  style of a new node is 2.5 µs (the volatile rules are matched for
  every node, about 1 ms; the key of the match memo, 0.4 ms; the sheets
  and computed styles that are not shared, about 1 ms; the rest is the
  walk), the markup of a row 0.11 ms (60 nodes of `<show>` among them),
  layout and placing 1.6 ms each. A faster way would build a row from the row before it
  (its nodes, sheets and styles) and not from its markup.
- `build_layers` still walks all lifted nodes when one of them or a
  node above one was styled or the tree changed: 0.12 ms with 46 rows,
  twice in a frame of the probe.
- The `splice_list` itself (`Signals::intern`, 3,440 names of fields):
  1.4 ms, outside `ui.update`. The fields are bound one by one.
- A row that is the last child is not as the rows before it for the
  match memo (`:last-child` is read): when its kind was never the last
  one before, its nodes are matched rule by rule.

Tests: `src/feed_landing_tests.rs`
(`new_rows_cost_the_same_at_the_end_of_a_long_list`,
`the_generated_nodes_of_new_rows_are_made_with_them`),
`tests/feed_landing.rs`
(`new_rows_allocate_the_same_at_the_end_of_a_long_list`),
`tests/common/feed_page.rs` (the page), `rf-markup/tests/selectors.rs`
(a rule without `content`). No golden changed. The random tests
(`incremental_tests`, `bughunt_tests`, `template_equivalence_tests`)
were run with more cases and other seeds before and after: the same
cases fail in both (they are known).

### 20. A page of new rows, round two: the real app's frame (2026-12-03)

Gap 523 again. Section 19 left the port's probe at 11.3 ms for 20 rows
that land after 20. The real app took 24.2 to 26.9 ms for the frame of
the same page, and it was the last frame of News over 8.3 ms. The port
wrote the zones of that frame, the page around the feed and every write
of the frame to a file (`out/news-landing-tree.txt` in its repository).
This round had two questions: what makes the app twice the probe, and
what is left in the probe.

**How it was measured.** The machine ran other builds all the time, and
the times of one binary moved by a factor of two between runs. So the
probe's copy got a counter of the instructions the frame runs in user
space (`perf_event_open`, read before and after the frame). The count
is the same to 0.1 % from run to run, whatever else the machine does.
It is the measure of each change below. The times are the median of 9
runs of `ui.update`, the baseline and the new build one after the
other; they are a rough guide only. "Before" is 2d6675a3.

The port made the rows smaller while this round ran (51 fields a row,
not 172) and recorded the probe again. With that recording, the page
cut down to the feed as the probe has it:

| Pass | Instructions before | Now | `ui.update` before | Now |
|---|---|---|---|---|
| 0: 20 rows land in an empty feed | 162.8 M | 143.9 M | 13.6 ms | 12.0 ms |
| 1: 20 rows land after 20 | 154.7 M | 130.5 M | 11.6 ms | 9.9 ms |
| 2: 6 rows land after 40 | 53.5 M | 44.6 M | 4.5 ms | 3.8 ms |
| 3: 1 row lands after 46 | 23.2 M | 19.2 M | 2.5 ms | 1.9 ms |

And with the app's whole frame around the feed (`--app`, see below):

| Pass | Instructions before | Now |
|---|---|---|
| 1: 20 rows land after 20 | 163.5 M | 132.6 M |
| 2: 6 rows land after 40 | 61.4 M | 46.0 M |
| 3: 1 row lands after 46 | 30.7 M | 20.4 M |

The `splice_list` itself (`app.calls`, not in `ui.update`), for 20
rows of 172 fields: 1.36 to 0.64 ms.

The goal was the real frame under 8.3 ms. It is not reached: see
"Not done" below.

**The app against the probe.** The app's frame of pass 1 is, in ms:
the app's poll 3.5 (it builds the 172 fields of each row and sends the
splice), the first update 16.5, the app's after-update 2.9 (pictures,
its own measures), a second update 1.5, the display list 0.3. The
probe's first update for the same rows was 12.8 in the port's run. So
6.4 ms of the 24.2 are the app's own work, and renderfi's part was
about 1.4 times the probe's.

The probe's copy can mount the app's whole frame now (`--app`: the
app's `ui/` folder, its shell with the top bar, and the anchors of the
137 screens, drawers and sheets that are not mounted; 4,184 nodes
against the app's 4,203). At the baseline that frame cost 7 to 8 M
instructions more than the page cut down to the feed, for every
landing, whatever the number of rows: a third more for one row. That
is one of the costs that grow with the page (the first point below).
Now the app's frame costs 1 to 2 M more.

That does not explain all of the app's time. The first update of one
row took 6 ms in the app and 2.9 ms in the probe with the app's frame
(baseline). What the probe does not have is the app's memory: 134 MB
of pictures and the app's own data, touched between the updates. The
same instructions take longer there. That was not measured here (the
app was not run), so it is the reading that fits the numbers, not a
finding.

Four things of the app's frame were renderfi's. All four were in the
probe too; the first one costs more with the app's frame:

- **A walk over the whole page at every landing.** The port's sheets
  have `.stp-cell-add:is(:has(svg), :has(.stp-cell-dot))`. The nodes
  that a `:has()` is on (its subjects, asked again when a node that
  its argument can match comes or goes) are those that fit the
  compound it is in. Inside the `:is()` that compound is empty, so
  every node was a subject of `:has(svg)`: each icon of a new row
  marked every node above it, up to the root. The root then ran
  `:root:has(.pillnav)`, `html:has(.bottomnav-shell)` and
  `:root:has(.np-feed--covers)`, each a walk over the page until the
  class is found. Such a
  `:has()` is on the element of the compound around the `:is()` now
  (`.stp-cell-add`), and the nodes above a new icon are not asked.
- **Every watched row was looked at.** When a node was new to an
  intersection observer, its pass went through all parents of
  observed nodes, not those near the view: with `on-intersect` on each
  row, a page of new rows cost every row of the list. The parent of a
  new node is among the parents to look at anyway. The allocations of
  the frame in `tests/feed_landing.rs` grew with the list for this
  (10,943 after 12 rows, 11,349 after 96); now 10,101 and 10,049.

- **A second update for nothing.** Each row of the feed has
  `on-intersect`. The observer's first entry for a new row below the
  view said "not in view", and renderfi wrote `in-view = false` to a
  node that never had the property. That is a change of a property: the
  20 new rows were styled once more in the frame's next update, and the
  layers were built again (`build_layers`, twice a frame). `in-view` is
  false without being set, so the write is left out (not for a node
  that binds `in-view` to a signal). The frame of a landing is one
  update now.
- **207 nodes styled for one row of 93.** The row of pass 3 has a
  `span` that holds a block, and anonymous texts with boxes in them.
  Such a node is a block container, or has a box, by what its children
  turn out to be, and it is styled before them. It asked for one more
  round, and in that round it was matched again with all below it; then
  it laid its children out another way and they were matched a third
  time with all below them. The node is styled again alone now, from
  the rules it matched. (Its children are still matched again when it
  lays them out another way: `restyle_children`. That one must stay as
  it is for a node that hides and shows what is in it.) The probe
  styled 183 nodes for the row before, 141 now.

Besides the new nodes, the row that was the last one is styled, and
the children that `restyle_children` matches a second time (see "Not
done").

**What was found in the probe**, one commit each, with the
instructions of pass 1 and pass 3 after it:

| What | Pass 1 | Pass 3 |
|---|---|---|
| Before | 161.9 M | 23.5 M |
| A rule with `:has()` was asked of every node | 150.2 M | 22.5 M |
| A node with a style property of its own computed its style | 145.1 M | 23.2 M |
| A text or span that learns of its children was matched again with all in it | 145.1 M | 22.3 M |
| An icon with `width="24"` made its own sheet | 140.8 M | 22.0 M |
| The names of signals used the slow hash | 137.5 M | 21.9 M |
| The table of names held a copy of each path | 136.0 M | 21.9 M |
| `in-view = false` styled each new row once more | 134.2 M | 20.1 M |
| Every watched row was looked at | 134.1 M | 19.7 M |
| A `:has()` in an `:is()` was on every node | 133.8 M | 19.4 M |

(With the first recording, 172 fields a row. The last change shows
with the app's frame: one row 26.7 to 20.6 M.)

- **Volatile rules.** The rules that look at siblings or children are
  not in the match memo, and were matched for every node. Three rules
  of the port's sheets are filed under no class: `:root:has(.np-feed--covers)`,
  `.news-list:has(.np-feed--covers) > :not([data-section])` and
  `.np-reel:has(...) :is(.np-reel-stage, .np-post-track, .np-post-page)`.
  Each new node was asked all three: 5,892 tests for 1,965 nodes. The
  part of such a selector without what makes it volatile is as stable
  as a stable rule (`stable_part`: `.news-list > :not([data-section])`
  of the second one). A node that does not match that part does not
  match the rule. The match memo keeps, with the stable rules of a
  chain of alike ancestors, which volatile rules can match
  (`StyleIndex::volatile_candidates`), and only those are asked: 314
  tests now. In tests every use is compared with the answer of all
  volatile rules.
- **Computed styles.** The style of a node is computed once for alike
  nodes (`ComputeCache`). A node with a style property set on itself
  was never alike: every `<show>` (it has `display` set), every picture
  with a `style`. And one style was kept per type and sheet, so the
  texts of a row, which stand under parents with other fonts, put each
  other out. The style properties of the node are part of what is
  compared now, and 16 styles are kept per type and sheet. Of 1,985
  nodes styled, 1,077 computed their style before, 237 after this
  change (120 of them icons: the next one).
- **`attr()`.** A sheet with a value from `attr()` was the node's own.
  The HTML preset has `:where([width-hint]) { width: attr(width-hint
  ...) }` for every node with a `width` attribute: each icon of each
  row made its cascade again, 120 of the 132 sheets made for the 20
  rows. Such a sheet is kept with what each `attr()` read, as the
  sheets with `inherit` are, and an alike node with the same values
  takes it. With `sibling-index()` a sheet is still the node's own.
- **Signal names.** `Signals::ids` was a map from the path to the
  signal with the standard hash, and a copy of each path as its key.
  A page of 20 rows makes 3,440 names. Each was hashed twice and
  copied; and when the table grew, every path in it was read again for
  its hash, each from another place in memory. That last part does not
  show in the instructions, it shows in the time: 1.36 to 0.64 ms. The
  table is a map from the hash of the path to the signal now (`Names`);
  the path is in the signal.

The counts of `src/feed_landing_tests.rs` (five rows land after 12 rows
and after 96; the page got `:has()` rules that are filed under no
class, a `span` that holds a block, a node with `attr()`, and rows
that are watched with `on-intersect`):

| Five rows, 413 nodes | Before | Now |
|---|---|---|
| Rounds of style and layout in the frame | 2 | 1 |
| Nodes styled | 463 | 438 |
| Rules asked per new node | 23.9 | 15.2 |
| Styles computed | 318 | 9 |
| Sheets made | 9 | 8 |
| Allocations of the frame, after 12 rows | 10,943 | 10,101 |
| Allocations of the frame, after 96 rows | 11,349 | 10,049 |

**`Ui::frame_work`.** The port asked for it: `Ui::stats` is the last
update that did work, and after a frame with two or three updates that
was a small one (20 nodes styled), so the numbers of the big one were
gone. `FrameWork` has the count of the updates of the frame, their sum
and the one that took the longest.

**`Ui::select` after a landing.** Also from the port: the tables of
names for selector matching (`FrameState::names`) were made again
whenever an atom was new, and new rows bring new atoms. The new names
are added now. `select(".np-reel-stage")` right after a row landed:
0.37 to 0.22 ms (0.16 ms of it is the walk over 4,659 nodes).

Not done:

- The real frame is not under 8.3 ms. The port's last run (before
  this round's changes) has 19.8 to 23.7 ms for 20 rows, of which 2.2
  are the app's own. renderfi's update for 20 rows of 100 nodes is
  about 10 ms in the probe: 15 to 20 % less than before, not the half
  that the goal needs. What is left is spread over every step, about
  in these shares: the markup of the rows 17 % (the bindings of a row
  are set up one by one: 24 allocations a node), the style of the new
  nodes 26 %, layout 11 %, places and text 10 %, the generated nodes
  4 %, what the new rows change around them 3 %. No part of it grows
  with the list or the page. To land 20 rows in one frame of 8.3 ms, a
  row must be built from the row before it (its nodes, sheets, styles
  and bindings), not from its markup. That is a change of the design
  and was not started. Until then an app can land a page in parts: 6
  rows are 3.8 ms in the probe.
- The app's frame was not run here with these changes. The port's next
  run will tell what they give there.
- The key of the match memo is made for every node (0.4 ms for 20
  rows). A row that is the last child is still a kind of its own
  (`:last-child` is read), and the port's sheets have
  `.np-post-page:first-child > ...` rules above other nodes, so the
  nodes below a first or last child can not share with the others.
- A `:has()` that looks into a row is run once for each node that asks
  (6 nodes of a row ask the same `.np-reel:has(...)`): 0.2 ms for 20
  rows. The answer could be kept for the pass.
- The rules for the shapes inside an icon are looked up for each icon
  (`svg_shapes::shape_declarations`, 0.3 ms for 120 icons), and a
  `transition` is read from its text for each node that has one
  (102 nodes, 0.1 ms).
- `build_layers` still walks all lifted nodes after a change of the
  tree: 0.12 ms with 46 rows. It runs once a frame now, not twice.
- `restyle_children` matches the children again with all below them
  when a node lays them out another way. For new rows that is the
  block in a `span` (4 nodes a row in the test page).

Tests: `src/feed_landing_tests.rs` (the counts above, limits for the
styles computed and the nodes styled,
`watched_rows_that_land_cost_the_new_ones`,
`the_work_of_a_frame_is_the_sum_of_its_updates`,
`select_knows_the_names_that_came_with_new_rows`),
`tests/feed_landing.rs` (26 allocations per new node at most, 29
before), `rf-markup/tests/selectors.rs`
(`the_candidates_of_volatile_rules`), `rf-markup/tests/invalidation.rs`
(`a_has_inside_is_takes_the_compound_around_it`),
`src/tree_values_tests.rs` (`nodes_with_the_same_attr_share_a_sheet`),
`src/signal_tests.rs` (`names_with_the_same_hash_are_told_apart`). No
golden changed. The random tests (`incremental_tests`, `bughunt_tests`,
`template_equivalence_tests`) were run with RF_CASES=600 before and
after: the same four tests fail in both, at the same case and seeds
(`bughunt_moving_styles` case 227,
`selector_changes_match_a_full_restyle`, and the two of
`template_equivalence_tests` with RF_SEED 14232888736938867754 and
7873582877288490601). They are known.

### 21. What a landing costs apart from its rows (2026-12-03)

Gap 523, third round. The port's real app at 7b95e8f3: one story that
lands styles 163 nodes in 3.8 to 4.4 ms, about 25 us a node, where a
page of 20 stories is about 3 us a node. So a landing has a large part
that is not its rows. The probe shows it too.

**How it was taken apart.** The probe's copy got two switches. `ROWS=n`
lands only the first n rows of the recorded page, so the slope (one
more row) and the rest (a landing with no row) come apart. `TWICE=1`
lands the rows, takes them out and lands them again, and measures the
second time: what a landing costs when rows like these were seen
before. The measure is the instructions of the frame, as in section
20. "Before" is 8394e69b.

| The frame of | Before | Now |
|---|---|---|
| Pass 1 with 0 rows | 0.02 M | 0.02 M |
| Pass 1 with 1 row (2,061 nodes on the page) | 11.5 M | 10.1 M |
| Pass 1 with 2 rows | 17.7 M | |
| Pass 1 with 5 rows | 34.9 M | |
| Pass 1, 20 rows | 130.6 M | 129.2 M |
| Pass 0, 20 rows into an empty feed | 144.0 M | 139.0 M |
| Pass 2, 6 rows | 44.7 M | 43.4 M |
| Pass 3, 1 row (4,659 nodes on the page) | 19.2 M | 17.2 M |
| Pass 3, the same row a second time | 14.1 M | 12.8 M |

One more row is 6.3 M. So the frame of one row had 5.3 M that are not
the row's on a page of 2,061 nodes, and about 8 M on a page of 4,659;
and the row of pass 3 costs 5 M more the first time than the second.
That is three different things.

**1. A row of a new kind.** The story of pass 3 is the first one with
a text cover. Rules with `:has(> .np-cv-cover--text)` match its row,
its stage, its track and its page, so 11 of its nodes have sets of
rules that no node had before: their rules are matched one by one (42
of 126 nodes are not in the match memo) and their sheets are made (11
cascades, each with a copy of the page's map of variables). This is
the row's own work, done once for a kind of row. It is most of what
the port sees: its run starts the app anew for each landing, so each
story it lands is the first of its kind. In an app that runs on, the
next story of that kind takes its rules and sheets from the first.
Cut here:
- The names that a rule needs somewhere on the page are asked by
  their hashes (`Entry::needs`, `Element::document_may_have_hash`). A
  rule that was asked again read the text of each name from another
  place in memory: 2 % of the frame's time, for few instructions.
- When a new name comes to the page, only the rules that could match
  nothing are asked again. All rules were.
- A rule whose subject is `:is(ul, menu)` or `:where(.a, .b)` with no
  name next to it is filed under each of those names. It was asked of
  every node that the memo did not know.

**2. Work per kind of new node, times all `:has()` rules.** When
children come, each `:has()` rule of the sheets is asked whether a new
node can fit its argument (`has_rules_of_children`). Alike nodes were
asked once, but each kind of node was asked every rule (150 rules in
the test page), the same for one row as for five. Now the rules are sorted out once per update: a rule whose
argument names something that the page does not have is not asked
(the names in use have the new nodes' names already), and a rule that
one new node fits is not asked again. Rules asked for one new row of
the test page: 3,330 before, 786 now.

**3. Work that grows with the page.** Two more things were asked in
every update: which `@media` rules hold (a look at every rule; kept
now while the sheets and the window's size stay), and whether a
`::before` rule reads a variable (a look at every such rule; found
once now, when the index is made).

**The last row of a list.** Not in the port's page, where the rows
are not the last children of their parent, but in the test page and
in most lists: the match memo took a row that is the last child as a
kind of its own, with all in it, because a rule may read
`:last-child`. So the last row of each landing was matched rule by
rule, and a landing of one row was that row. A rule can tell a node
below a last child from another only when a compound that is not its
subject asks for the place (`.page:first-child > .cover`). The index
lists those compounds (`StableInputs::edges_above`), and a first or
last child that fits none of them is, for the nodes below it, as its
siblings are (`MatchMemo::chain` gives two numbers: the node's own,
and the one its children hang on). One new row of the test page: 57
of 93 nodes known to the memo before, 91 now.

Count test: `one_new_row_costs_its_share_of_five` in
`src/feed_landing_tests.rs`. On a page that had a landing, one row
and five rows land; what one row costs more than a fifth of five, in
rules asked, has a limit (736 now, 3,190 before), and the memo must
know the row. The limit of rules asked per new node is 5 (16 before).

A thing found on the way: the HTML preset gives `html` its `light`
class after the first frame. What the match memo kept in the first
frame is then for another root, so the first rows that land after it
are matched rule by rule once. The test lands rows once before it
counts.

Not done:

- The frame of one row is still 10.1 M on the small page, where a
  row's share is 6.3 M. What is left grows with the positioned nodes
  of the page, not with the rows that land: `build_layers` makes the
  list of lifted nodes again after any change of the tree (1.2 M with
  46 rows), and the display list asks for each lifted node whether it
  is far from the view (`lifted_far`, 1.1 M). Both want a list that
  follows the changes, which is a larger change.
- A row of a new kind: its rules and its sheets are still made. A
  sheet copies the map of variables of the page for a node that sets
  one (`resolve_vars`).
- The times of the real app were not taken here. In the probe the
  frame of one row is about 2 ms either way; the app's 6 ms for it is
  not reproduced, as in section 20.

### 22. Positioned nodes cost what changed (2026-12-03)

Gap 523, fourth round: the part of a landing that grew with the
positioned nodes of the page, not with the rows that land (section 21,
"not done"). Three things looked at every positioned node after any
change of the tree:

- `build_layers` made the lists of lifted nodes (a `z-index`, `fixed`,
  `sticky`, an absolute box drawn after its in-flow siblings) again from
  all of them: the path above each one, the stacking context of each,
  the order of all in the tree.
- `find_escapes` (gap 560) asked every absolute box of a web page for
  its containing block again, after any change of a style.
- The display list asked, for each lifted node of a stacking context,
  whether it is far from the view (`lifted_far`), in every list: a feed
  of 500 cards with two badges each made 1,004 tests per frame, also in
  a scroll frame.

**The lists follow the changes** (`src/lift.rs`). `layers` and
`lift_path` are kept. `lift_path` is a `PathMap`: each node counts the
lifted nodes and the children on the path that it holds, so a node
comes or goes with its way up to the first node that stays. Each node
on the path keeps what the lists read of it (`lift_key`: it has a style
and a place, is a span, makes a stacking context, clips, fades, moves,
its opacity). An update looks at:

- the nodes that came into `lifted` or left it (`lift_log`);
- the nodes on the path that were put under another parent (the tree
  marks them `SELECTORS`) or taken out;
- the nodes on the path that were styled again, placed or no longer
  placed, or that a widget places (`lift_touch`): when the key changed,
  the lifted nodes below it are made again;
- the top layer, and the boxes whose escape changed.

The marked nodes are taken out of their lists and put back in at their
place: in paint order, so that the next new row comes right after the
one before it (one test of the place). When most of the lifted nodes
are new (more than 64, and more than half), the lists are made from all
of them, in one walk. In tests every update checks the lists, the path,
the skips of gap 560 and their chunks against lists made from all
lifted nodes, as `lift_positioned` does.

`find_escapes` follows the same way: `abs_path` has the absolute boxes
of a web page and the nodes above them, with what `escaped_from` reads
of each (`abs_key`). Only the boxes that came or left, were styled, or
have a node above them that was moved or whose key changed are asked
again. The tests check the result against all boxes.

**Chunks far from the view.** Each list of a stacking context is cut
into chunks of at most 32 nodes that share a frame: the nearest scroll
container above them (`overflow: scroll` or `auto`), or the context.
`lift_entry` finds it on the way up, and makes a node one to test on
its own when a node between moves it or fades it (a transform, an
opacity, an effect, a widget that places it). The display list tests a
chunk at its frame first: its ink (kept, made again when `ink_sync`
drops the ink of one of its nodes) against the clip there. A clip
between a node and its frame only makes the node's clip smaller, so a
chunk outside is all outside. What moves a node without an update, a
glide, a motion pose, a box that clips and was scrolled by a script,
turns the test off for the chunks above it (`lift_unsettled`). With the
tree of the last update, the test whether a lifted node is still below
its layer (`holds`) is not needed either.

The probe (as in section 21: the instructions of the frame, median of
3 runs; "Before" is d05917a3, "Now" is the same with this change):

| The frame of | Before | Now |
|---|---|---|
| Pass 1, 1 row (2,061 nodes on the page) | 12.07 M | 11.07 M |
| Pass 1, 20 rows | 134.7 M | 135.2 M |
| Pass 0, 20 rows into an empty feed | 143.6 M | 143.7 M |
| Pass 2, 6 rows | 48.1 M | 46.4 M |
| Pass 3, 1 row (4,659 nodes on the page) | 21.42 M | 18.96 M |
| Pass 3, the same row a second time | 16.91 M | 14.49 M |

So a landing of one row costs 1 M less on the small page and 2.4 M
less on the large one. A landing of 20 rows costs about the same:
there the new rows are most of the work, and putting a node into the
kept lists and paths costs a little more than making it from nothing.

`scale_bench` (a scroll frame of a feed with a chip in each card,
`RF_SCALE_N=10,400`): the counts are the same, the display list of
the frame at 400 cards took 6 us, 28 us before (the document scrolls:
7 us, 30 us before), as at 10 cards.

Count test: `a_landing_costs_its_own_badges` in
`src/feed_landing_tests.rs`. A feed of 10 cards and one of 500, each
card with two lifted badges, in a scroll container: one card lands.
The work of the lists (`Totals::lifted`: nodes looked at on the path
and entries made) is 16 for both. The display list after it makes 25
tests of lifted nodes and chunks with 10 cards and 83 with 500 (1,004
before); a scroll frame in the middle of the feed makes 115 (1,004
before). The landing test of the feed page
(`new_rows_cost_the_same_at_the_end_of_a_long_list`) counts the work
of the lists too: the same for 12 and for 96 rows.

Not done:

- A frame still tests each chunk of a stacking context: a list of
  1,000 badges is about 32 tests and the badges of the chunks near the
  view, not only what is near.
- `place_in_containing_blocks` still asks every absolute box of a web
  page whether a box on its way up to its containing block moved, in
  each update with a layout, and `place_anchored` places every anchored
  node.
- Each row that lands adds its absolute boxes and the nodes above them
  to `abs_path` (about 0.3 M for 20 rows of the probe).

### 23. A guard against hidden work (2026-12-03)

The rule: a frame costs what is on screen, and an idle frame costs
nothing. Sections 15 to 21 found cases of the rule one by one. The
guard looks for them at random: `crates/renderfi/src/hidden_work_tests.rs`.

It builds a random page (HTML preset or renderfi markup) from scroll
containers, the document scroller, 2D, 3D and moving transforms,
layers, `z-index`, fixed, sticky and absolute boxes, boxes that escape
a clip, `content-visibility`, `visibility: hidden`, pictures, text,
intersection observers, animations and transitions. Then it builds the
same page with 120 rows more in each place that hides them: below the
fold of a scroll box and of the document, outside a clip, in
`display: none`, far away under a transform, in a closed `details` and
`dialog`, in hidden tabs, under `content-visibility: hidden`. Both run
the same frames: idle, pointer moves with a hover, a small change of
style in view, scroll frames of the boxes and of the document, and
animation frames. Counted per kind of frame: nodes styled, rules
tested, nodes laid out, sizes measured, texts shaped, nodes painted,
display list commands, pictures placed and decoded, observer checks,
nodes the hit test visits, and the GPU builder's draw calls, instances,
passes and pictures (`FrameCounter`). No counter may grow with the
extra content, and the idle frame must be all zero. The only slack is
one GPU instance and one draw call per frame drawn (a scroll bar's
thumb has another length).

60 cases run in the merge gate (1.6 s); `RF_CASES=3000` took 81 s and
passed. A failure prints the seed, the counters that grew and the
smallest page that still fails, with its markup.

Found and fixed (each a commit with a named test):

| What | Counter, before | Test |
|---|---|---|
| A closed `details` showed rows with a `display` of their own (the preset's rule was in its layer, and a page rule won) | a parity bug: the rows were laid out and painted | `a_closed_details_hides_content_with_a_display_of_its_own` |
| The image pass placed every picture below a sticky, a fixed or a lifted box one by one; a page with an opacity layer lifts every positioned row | pictures placed per change in view: 60 rows 60, 300 rows 300; now the same | `pictures_in_sticky_hidden_and_lifted_boxes_are_not_placed_by_a_change_in_view` |
| The intersection observers measured every row of a group near the view (64), every hidden row of a shown parent, and every row below a lifted box | rows measured in four paint frames: 8 rows 32, 200 rows 800; now the same | `rows_far_from_the_view_are_not_measured_in_a_frame_that_paints` |

Found and not fixed (left out of the extra content in `known()`, with
the place to fix and a seed; `RF_KNOWN=1` puts them back):

- A box with a `z-index` in a `display: none` box is still a lifted
  box of its stacking context: each repaint walks toward it (layers.rs,
  `build_layers`). 120 hidden badges: 120 more nodes painted a frame.
- Boxes with a `z-index` that escape a clip (gap 560) to a place far
  off the page are painted and hit tested in every frame (`lifted_far`).
- Below a 3D transform nothing is left out: rows moved far away are
  painted, lifted boxes far below the view are walked, the image pass
  places every picture, the observers measure every row.
- Below a moving transform (an animation) the kept pieces hold all of
  the subtree: rows far away are in every frame's display list.
- Below any transform, and below a sticky or a fixed box, the
  intersection observers measure every row (`near_nodes`,
  `observer_view`).
- Animations of nodes that are not on screen run in every frame: styles,
  layout and paint (120 pulsing rows below the fold: 600 nodes styled
  and 120 laid out a frame). Fixed in section 24.

### 24. Animations that no one sees sleep (2026-12-03)

The guard of section 23 found that animations of rows that are not on
screen ran in every frame. A moving node that cannot be seen sleeps
(sections 7 and 18): it is not styled, so it is not laid out or painted
either, and its clock runs on. But three cases kept it awake:

| What | Counter in the animation frames, before | Now |
|---|---|---|
| A pulsing row (opacity) with a badge (`z-index`) below the fold of a scroll box or of the document | 400 more nodes styled a frame for 360 rows (RF_SEED=6628638513270761569, 10151462480403174602) | 0 |
| A pulsing row in a box moved far away by a transform, also under a sticky box or a filter | 120 more nodes styled a frame | 0 |
| A turning picture (`transform: rotate`) in any row out of view | 120 more nodes styled a frame | 0 |

What was done (in `crates/renderfi/src/`):

- **A node with a lifted node inside never slept** (frame.rs, `unseen`).
  Such a node is on `lift_path`, and that alone said "may be seen". A
  lifted node is drawn from its stacking context, but at its layout place
  and inside the clips above it, so the ink of the node holds it. Now
  only a lifted node that a box above does not clip (gap 560), or a fixed
  node inside, keeps it awake.
- **A box above that is drawn elsewhere stopped the test** (`clip_of`
  gave up at any transform, filter or sticky box). The test now walks up
  from the node (`outside_through`): each box that clips cuts what the
  node draws, a 2D transform at rest moves it, a filter spreads it by its
  blur and shadow, a sticky box moves it by what it sticks now
  (`sleep_pass` looks again after each scroll). A box that clips below a
  3D space or a fixed box still hides all.
- **A moving transform never slept**: its motion could bring it into
  view. Now the keyframes and transitions of a `transform` list give how
  far it can go (animate.rs, `Reach`): per place of the list, the longest
  move, the largest scale, or a turn by any angle. Lists of one shape
  blend place by place, so every frame stays inside. An easing that
  overshoots (a Bezier curve with a y out of 0 to 1), skew, matrices, 3D,
  the single `translate`, `rotate` and `scale`, a motion path and a
  moving origin give no reach. With a reach, the ink of the node
  (`ink_of`) is a square around the transform's origin that holds every
  frame; the display list culls with it too. A slide of 1000 px from
  below the fold can reach the view, so it runs.
- **A layout that moves runs on**, as in browsers: it can push the boxes
  that are seen. It sleeps only where nothing of it is laid out:
  `display: none`, or inside a box whose content is skipped
  (`content-visibility: hidden`, or `auto` far from the view).
- **A `visibility: hidden` node with children** slept only when it had
  no children. Now it sleeps when no node inside is `visible` (a walk of
  at most 64 nodes).

What browsers do: Chromium does not run the main thread work of
animations of composited properties (transform, opacity) that are off
screen, nor anything under `content-visibility: hidden` or in a hidden
frame. Animations of layout properties keep running. renderfi now does
the same, also for colors and other paint properties, which have no
compositor.

The events of a node that sleeps (`animationiteration`, `animationend`,
`transitionend`) still come on time: they are worked out from the clock
(animate/events.rs), and `next_frame_in` wakes the loop for them.

An animation in its delay did not count as moving: a slide that waits
below the fold slept, and when the delay ended nothing looked at it
again until the view changed. Now a node whose animation in its delay
will move its transform or layout does not sleep (`will_move`).

The guard now puts pulsing and turning rows in every place that hides
extra content (`known_moving` is gone). `RF_CASES=2000` passed (55 s).

Tests: `sleep_tests.rs` (`an_off_screen_pulsing_row_costs_no_style_or_layout_per_frame`,
`a_layout_animation_that_pushes_visible_content_still_runs`,
`a_hidden_pulse_sleeps_until_a_child_shows`,
`a_slide_in_its_delay_does_not_sleep`), `motion_events_tests.rs`
(`a_turn_that_sleeps_below_the_fold_sends_its_iterations_and_end_on_time`).

Not done:

- A turn is bounded by a circle, whatever its angles. A small wobble
  (`rotate(0deg)` to `rotate(1deg)`) of a large section reaches as far
  as a full turn, so rows far away under it stay awake.
- A moving transform of a box that also has a static `translate`,
  `rotate` or `scale`, or a motion path, never sleeps.

### 25. Lifted boxes that are hidden or far off the page (2026-12-03)

Two findings of the guard (section 23), fixed, and taken out of
`known()`: the guard now puts this content into its pages.

**Lifted boxes in `display: none`.** A box with a `z-index` inside a
`display: none` box stayed on the list of lifted boxes of its stacking
context. Every repaint walked toward it: one node painted for each
hidden box (120 hidden badges: 120 more nodes painted in a frame with a
change). Now `lift_entry` (`src/lift.rs`) stops at a `display: none`
box on its way up, as it did for a fixed box: the node is in no list.
The key of each node on the path (`lift_key`) has its display, so the
lists follow when a box is hidden or shown; the tests compare the lists
with lists made from all lifted nodes after each update, as before.

**Boxes that escape a clip far off the page.** An absolute box whose
containing block is above a box that clips (gap 560) was never left
out: `lifted_far` gave up on it, and its chunk had no frame. 120 such
boxes 7,000 px to the left: nodes painted 466 -> 6,706 and display list
commands 1,326 -> 7,566 in a frame; the hit test visited 22 -> 262
nodes (another page: 25 -> 1,465). Now:

- `lifted_far` works out the clip and the scroll offset of the node's
  parent without the boxes that do not clip it (`between_skipping`):
  the way down to the box above the topmost of them is shared with the
  other nodes of the layer; the rest is walked for the node alone.
- `lift_entry` finds a frame for such a node too: the boxes it escapes
  do not scroll it, so they are no frame of it, and the walk goes past
  them to the next scroll container or the context. So the boxes far
  off are in chunks of 32, tested as one.
- The hit test tests the chunks of a layer against the point as the
  display list tests them against the clip (`chunk_far` with the point
  as the clip), then each node of a chunk that is not far
  (`lifted_far`). What the hit test walks to does not hang on where the
  chunks were cut: a test of the chunk alone gave other counts for the
  same page after other landings.

The guard's boxes far off now sit side by side at the height of the
box in view, and that box has a text as they do. The ink of a box holds
the lifted boxes inside it, also those that escape it: boxes spread
above and below the view (or a text that reaches 3 px higher) made the
box above them reach the view, one node painted for the section, not
one per box.

Count tests: `boxes_that_escape_a_clip_far_off_the_page_cost_nothing`
and `lifted_boxes_in_a_hidden_box_are_in_no_list` in
`src/clip_chain_tests.rs` (a repaint and two hit tests: the same nodes
painted, commands and hit test visits with 0 and with 120 boxes).
`RF_CASES=2000` of the guard: passed (63 s).

Not done:

- The ink of a box holds the lifted boxes inside it. Below a turned box
  (a 2D rotation) boxes far to the side turn up or down with it, and the
  box around the ink of the boxes above them reaches the view: those
  boxes (one node each) are walked. Left in `known()`
  (RF_SEED=1985573260227007242).
- Below a 3D or a moving transform the boxes that escape far off are
  still painted (the work of section 23's other entries).

### 26. Far content below 3D and moving transforms, and in pinned boxes (2026-12-03)

The guard of section 23 had four findings of one kind. Nothing was left
out below a 3D transform or below a transform that moves. The observers
left nothing out below any transform, nor in a sticky or fixed box. The
work of a frame grew with the content that was not on screen. They are
fixed, and the guard runs without these cases in `known()`.

Counts per scroll frame of `crates/renderfi/tests/scroll_scale.rs`, a
feed of 40 and of 320 cards (nodes painted, display list commands,
pictures placed). "Before" is a254ab33.

| The feed | painted before, 40 and 320 | now | commands before | now | placed before | now |
|---|---|---|---|---|---|---|
| below `perspective()` and a turn | 327, 2,567 | 28, 28 | 408, 3,209 | 34, 35 | 40, 320 | 7, 7 |
| in a `preserve-3d` space | 327, 2,567 | 28, 28 | 408, 3,208 | 35, 35 | 40, 320 | 7, 7 |
| below a transform that moves | 327, 2,567 | 64, 64 | 409, 3,209 | 80, 80 | 7, 7 | 7, 7 |
| cards with `translateZ(0)` each | 287, 2,247 | 26, 26 | 406, 3,206 | 35, 35 | 40, 320 | 7, 7 |

The intersection observers were counted too: the rows measured in
twelve frames (four changes in view, eight scroll steps). The page has
30 or 400 observed rows. The rows are below a moved, a turned, a
`perspective()`, a `preserve-3d` or a moving box, or in a sticky or a
fixed box. Before, 360 and 4,800 rows were measured in each case. Now
it is 84 to 97 for both lengths.

What was done (in `crates/renderfi/src/frame.rs` unless named):

- **The clip is mapped into the plane of a 3D node** (`clip_in_plane`).
  The matrix of the node's plane is a 3 x 3 matrix with a division by w.
  The four corners of the clip go back through its inverse. The box
  around them holds every point of the plane that can show in the clip.
  A child whose ink is outside that box is not visited. A point of the
  plane behind the eye is not drawn, and it does not come from a point
  of the clip. A plane can pass the eye inside the clip: then a corner
  of the clip is at the horizon of the plane or past it. Such a plane
  has no box. Nothing is left out below that node, and only there. A
  child can stay in the 3D space of its parent (`preserve-3d`). It is
  drawn through both matrices, so its clip is the one around the space.
- **A transform that moves keeps a clip for some frames**
  (`steady_clip`). A kept piece holds for one clip. With the clip of
  each frame, every piece below the node is made again in each frame. So
  the children get the frame's clip grown by its size. It stays while
  the frame's clip is inside it, as a layer keeps its part
  (`Chunk::view`). The lifted boxes of such a node are tested against
  it too.
- **A 3D transform at rest has ink bounds** (`turn_of`). A node with
  `translateZ(0)`, or with `perspective()` and a turn, makes its subtree
  flat. Its ink is the box around the corners of its subtree seen
  through the matrix. So the nodes above it are left out as a whole, and
  a card with `translateZ(0)` is no longer drawn in every frame. A
  `preserve-3d` node has bounds when all that is inside it is in its
  plane. Three cases have no bounds, as before. One is a node in the 3D
  space of its parent. One is a node whose matrix holds the
  `perspective` of its parent. One is a node with a corner behind the
  eye. The test for sleeping animations (section 24) uses the same
  bounds, so an animation far away below a 3D transform sleeps.
- **The hit test prunes inside a 3D space.** The point is in the plane
  of the node, where the children without a transform are. A child with
  a matrix of its own has no bounds and is always visited.
- **The image pass follows 3D transforms** (`near_images`). The near
  area and the view are mapped into the plane. Only a plane that passes
  the eye sends its pictures to `image_boxes`.
- **The observers follow transforms and pinned boxes** (`sight_step`,
  `near_nodes`, `view_step`, `Inside::Turned`). The walk takes the steps
  that a measure takes (`to_screen`, `node_homography`): a fixed box
  starts from the window's corner, a sticky box is moved by its stick, a
  transform is applied as it is now. Below a transform a box is tested
  where a measure puts it: the box in the window around its four
  corners, against the clips in the window. So the rows that are left
  out are rows for which a measure says "not in view".
- `node_homography` (space3d.rs) now places fixed and sticky boxes as
  `to_screen` does. A sticky box above a 3D transform was measured at
  its layout place.
- **The children of a 3D space that are all in its plane are not
  sorted** (`paint_order`). Their order is the tree's. Before, a scroll
  frame made the planes of all children and sorted them.

Checks:

- `leaving_out_what_is_far_changes_no_picture_and_no_observer_entry`
  (hidden_work_tests.rs) draws the random pages of the guard twice: as
  they are, and with a display list that holds every node
  (`RF_PAINT_CULL=0`) and observers that measure every node. The
  observer entries are the same (in view, ratio, the part in view). The
  CPU pictures are the same but for 1 of 255 at a few edges of text.
  300 cases passed.
- `crates/rf-vulkan/tests/culled3d.rs` draws eight scenes on Vulkan
  with both lists. The scenes are `perspective()`, the `perspective` of
  a parent, `preserve-3d` with children at their own depth, a plane
  through the eye, and 2D and 3D transforms that move. Each is drawn at
  two scales, three scroll offsets and six times. The pictures are the
  same, pixel for pixel.
- `rows_below_a_transform_or_in_a_pinned_box_are_measured_only_near_the_view`
  (observe_tests.rs) has the counts above, and the same entries as a
  pass that measures every row.
- `plane_tests` (frame.rs): 4,000 random planes and clips. No point of a
  plane outside its box shows in the clip.
- Two faults were put in to try the tests. With the box of
  `clip_in_plane` half as tall, both picture tests fail. With the
  observers' test moved by 60 px, the entry test fails.
- The guard: `RF_CASES=2000` passes. The goldens and the web probes are
  the same.

Found on the way, in the CPU renderer (not changed):

- A plane with perspective is drawn as a flat picture of the commands
  in it, which is then warped. How sharp it is follows the size of that
  picture. With fewer commands in the list the picture is smaller, so
  the pixels differ a little from a list that holds every node. The
  GPUs work out each shape per pixel and do not have this.
- The picture of a layer below a transform is not cut to the window. It
  holds the first 8,192 px of the layer. A layer below a transform with
  content 9,000 px away was drawn empty. With the far content left out
  it is drawn.

Not done:

- A child with a matrix of its own in a `preserve-3d` space, and a child
  of a node with the `perspective` property, still has no ink bounds.
  Each one is visited (one node, two commands), and what is inside it
  is left out. A carousel of 300 such cards costs 300 nodes a frame.
- Below a plane that passes the eye inside the view nothing is left out.
- An animation in rows far away, below a box that turns in an
  animation, does not sleep. What such a box can reach is a turn by any
  angle (`Reach`, `Step::Turn` in animate.rs), so the far rows can come
  into view. The guard leaves this case out (`known()`, with a seed).
  The display list leaves the rows out.
- Boxes that escape a clip to a place far off the page (section 25),
  below a turned box or a box that turns in an animation: the bounds of
  the box above them are the box around the turned far boxes, which
  reaches the view. One node per section is walked while the section is
  near the view. Left in `known()`, with seeds. Below `perspective()`
  and below other moving transforms such boxes are left out now.

### 27. A page of cards that lands in a feed: what is out of view waits (2026-12-08)

Gap 523 of the Litty port again: a page of 20 reels that lands costs
tens of ms of `ui.update`. A bench of our own now stands for it:
`examples/feed_bench.rs` with the page of `tests/common/feed_cards.rs`.
A card has an avatar, a title and text, a grid of 4 pictures with
captions on them, 6 tags, counts, 4 buttons with icons, a nested
`<repeat>` of 5 comments and a reply row: 193 nodes. The sheet has
rules that read the place of a card (`:first-child`, `:nth-child(odd)`,
`:last-child`, `+`). Each page lands with one `splice_list` at the
end, in a window of 393 x 852, one thread. The bench runs three forms
of the feed: a plain `<repeat>`, cards with `content-visibility: auto;
contain-intrinsic-size: auto 700px`, and a virtual `<repeat>`.

Median of 7 runs, ms, a Ryzen desktop with a load of 14 to 17 from
other builds (the runs of before and after one after the other).
"Before" is c31b8e69e.

| case | plain: before | plain: now | content-visibility: before | content-visibility: now | virtual |
|---|---|---|---|---|---|
| page 1 lands (0 to 20 cards, in view) | 14.2 | 13.0 | 18.2 | 4.9 | 5.0 |
| page 2 lands (20 to 40) | 14.7 | 12.7 | 19.2 | 3.5 | 0.3 |
| page 5 lands (80 to 100) | 19.3 | 15.0 | 25.7 | 4.1 | 0.2 |
| 5 cards put in at 2 | 13.6 | 8.4 | 20.6 | 1.2 | 2.7 |
| 5 cards taken out at 2 | 10.3 | 4.2 | 9.7 | 1.5 | 2.1 |
| 5 cards taken out at the end | 6.1 | 1.4 | 7.0 | 0.8 | 0.1 |
| a card moves | 7.2 | 1.7 | 6.7 | 0.3 | 1.1 |

The parts of "page 2 lands", plain now: markup (the nodes of the rows
and their bindings) 1.5, style 4.1 (4,022 nodes), layout 3.7 (2,965),
text 1.7, the rest of the update 1.0, the display list 0.5.

What was found and changed:

- **The validity of form fields walked the page.** With the HTML
  preset each change of the tree's structure checked every node of the
  page for being a field (`html_validity`): 1.9 ms after 20 cards, 5.4
  ms after 100, and in every frame that put in, took out or moved a
  card. Now it checks the nodes that changed (new nodes among them), the
  nodes below a node that moved, and the radios; and a table by type
  says at once whether a node can be a field.
- **`content-visibility: auto` did nothing in a page that scrolls with
  the window when a card had positioned parts.** A parent with a lifted
  node below it (here the captions on the pictures and the icons) was
  taken as "drawn anywhere", so every card showed. Each such card holds
  its own lifted nodes (paint and layout containment), so now only a
  lifted node that no `content-visibility` child holds counts.
- **What is inside a skipped node is not styled** until the node shows,
  as in a browser. A card that lands out of view costs its own style
  and box. When it comes near the view, the update that shows it styles
  it inside, all of it. A box that is a piece of a text (an inline
  span) is not skipped this way (its text lays out what is in it).
- **The early `::before` and `::after` of new nodes** (generated.rs)
  found the place of each new node in the tree with a walk up, and asked
  every new node both rules. Now one step per node, and a node that no
  such rule can fit by its id, classes and tag
  (`Index::generated_may_fit`) is passed over: 0.8 to 0.5 ms for 3,860
  new nodes.
- `ui.style` and `ui.apply` have zones for their steps now
  (`ui.style.mark`, `ui.style.walk`, `ui.apply.html_validity`, ...), and
  each list change has a zone `list <file>:<line>` (the row markup).

How the work is found for a frame: `Ui::frame_report` (and
`Ui::frame_causes`, causes.rs) says which list changes and signal
writes the frame followed, the markup that made nodes for each, and the
styles, layout and text of the frame:

    frame: 1 updates, 8.36 ms: style 3.52 ms (4002 nodes styled, 3800 of them new), layout 3.43 ms (2965 laid out), text 1.40 ms; display list 0.22 ms
      list feed.rows: 20 rows put in at 20; the row markup (<markup>:60) made 3800 nodes, 0 went, in 1.20 ms

Not done:

- A plain repeat still styles and lays out every new node: 13 ms for
  3,860 nodes, about 1 µs a node for the style and as much for the
  layout. A faster way would build a row from the row before it.
- A change above many cards (5 cards taken out at 2) moves the boxes of
  all cards below: 1.3 ms of `ui.text` and 0.8 ms of display list with
  100 cards. Boxes are kept in window coordinates.
- The display list of a plain feed grows with its cards (0.2 ms with 20,
  1.5 ms with 100): each card has positioned parts, so every card is on
  the path to a lifted node.

Found by the virtual form of `list_splice_tests`, and fixed after: a box
with `position: absolute`, `top` and an auto height was measured with
the room below it as a definite height. A flex column in it (a card of a
virtual list is such a box) then shrank its items, and a grid with
`overflow: hidden` (whose least height is 0) came out 0 or 14.5 px high
instead of 535 px, by the order of the updates. An auto height is now
the height of the content (CSS 2, 10.6.4), as in Chromium. A virtual
list also keeps no anchor at the start of its scroll range (CSS Scroll
Anchoring, 2.1 step 2): rows put in above the view show there.

Tests: `src/list_splice_tests.rs` (random splices, moves and field
changes against the list built at once: boxes and display lists, at the
top and scrolled; a page that lands out of view styles 20 nodes, not
3,860), `skip_tests` and `sleep_tests` (what is inside a skipped row
is not styled before it shows).

## Tried, and what came of it

| What | Result |
|---|---|
| Kept pieces made at once for every big subtree | +10 to 26% in the display list part of frames where all changes; replaced by "a piece from the second record on" (section 1, versions 1 to 5) |
| Recording a piece straight into a list of its last size, to save the copy | about 5%; removed |
| Building the list in one piece when half of the nodes changed | no gain for scrolling, and the timeline's zoom lost its gain; reverted (it is done when more than twice as many marks as nodes came in) |
| A texture for each region (dock area, panel, scroll container), put over the window when the region scrolls or moves | not built: it is not the same picture in every case (blending in other steps, no LCD text in a picture that is not opaque, other edge pixels at another place on the pixel grid), and the damage already leaves the regions that did not change alone, with no memory. See DESIGN 4.4 |
| Matching the instances between two changes one by one for a list that scrolls | every search fails there and cost 50 µs a frame; the search stops after 16 instances in a row without a match (section 6) |
| A run of rows that only scrolled, used again with an offset | not exact at first (glyph places in their last bits, rows partly in view); made exact with an origin per glyph run, and on by default (section 8, "exact scroll reuse") |
| Runs of 8 children instead of 4 | one changed label recorded 38 nodes instead of 22 (4.0 against 3.5 µs); 4 kept (section 8) |
| Looking for hello's memory in renderfi | of 39 MB resident, 26 MB are the Vulkan driver and libLLVM; the trace rings (3 MB of address space) were never resident |

## What costs the most now (measured shares)

| Where | Share | Note |
|---|---|---|
| Start of hello, 23.9 ms | Vulkan driver 17 ms (71%) | the device could be made on a second thread while the window and the UI are made: about 6 ms less for an app shell |
| Start of the app shell, 32 ms | Vulkan 17 ms (53%), first update 3.1 ms (10%: layout 1.7, text 0.8, styles 0.6), first frame 2.5 ms, window system 3.1 ms, markup 1.0 ms, style index 0.8 ms (built twice: once per stylesheet) | |
| One label changes in a list of 1,000 rows, 6 µs | update 3 µs (shaping the new text is 1.9 µs of it), display list 3 µs | the list records the run of the row and 6 nodes of the header (section 8) |
| Timeline scrub, 167 µs | layout 83 µs (50%), display list 19 µs, the rest is the app's own work and the native widgets' painting | |
| Timeline zoom, 202 µs | layout 108 µs (53%) | |
| Terminal, all rows change (50 colors per row), 3.6 ms of UI work | layout 1.96 ms (54%: styles 0.85 of it), sync of the nodes 1.03 ms (29%), display list 0.46 ms (13%) | the CPU render of that frame is 5.7 ms |
| Tree view with template rows, wheel step, 218 µs | style and layout of the row nodes that come into view | |
| Live charts on the GPU, 0.10 ms per frame (`bench/`, was 0.92) | GPU build 47 µs (cutting 4 lines of 200 points into pieces, and the damage of the 800 changed pieces, about half of it), the app's step 18 µs, update 9 µs | see "Live charts: line pieces on the GPU" |
| A display list command is 200 bytes (`size_of::<Cmd>()`; a paint is 64, a stroke style 32) | every pass over a list (GPU builder, damage, CPU renderer) reads it | `Cmd::Path` holds two paints and a stroke style inline and sets the size of every command; a box for them would make all commands much smaller. It changes the shape of a public enum that five crates match on, so it was left for a time when no other work is in those files |

## Signals: what a write costs (2026-11-29)

The state of the UI is in signals (docs/guide/state.md, docs/design/reactive-state.md). A write stores the value and puts the signal on a dirty list. The flush at the start of `Ui::update` goes to the readers of the written signals and to nothing else.

`cargo run --release -p renderfi --example signal_bench`: a UI with 100,000 bindings on 79,804 signals. The load takes 116 ms and the first flush of all signals 12 ms. Then one signal is written and flushed, 200 times; the table has the median.

| Case | Time | What the flush did |
|---|---|---|
| Idle flush (nothing written) | 20 ns | one check |
| An equal write, and the flush | 50 ns | nothing |
| 1 reader (an expression) | 230 ns | 1 expression, 1 property set |
| 1 reader, through a typed handle (`Signal<T>`) | 200 ns | no lookup of the path |
| 100 readers (plain paths) | 10 µs | 100 property sets |
| 100 readers (expressions) | 15 µs | 100 expressions, 100 property sets |
| 10,000 readers (plain paths) | 0.94 ms | 10,000 property sets |
| 10,000 readers (expressions) | 1.46 ms | 10,000 expressions, 10,000 property sets |
| 100 writes of one signal with 100 readers, one flush | 17 µs | 100 expressions, 100 property sets |
| A write, then a read of a computed signal | 110 ns | computed once, at the read |
| One field of a row; `count(rows, "done")` over 10,000 rows reads the list | 423 µs | 1 expression, 1 property set |

What the numbers say:

- The time follows the readers of the written signal: about 95 ns for a plain path and 150 ns for an expression, with 1, 100 or 10,000 readers. The other 90,000 bindings of the UI cost nothing.
- A frame with no write pays 20 ns. A UI with no signals has empty tables.
- A signal that is written 100 times before the update sets its properties once.
- A list function (`count`, `sum`, `min`, `max`, `any`, `all`) walks the rows when the list or a field of a row changed: 42 ns per row here. It runs only then, and only once per flush. A list function over a very long list that changes in every frame is the case for a number that the app keeps itself, or for an rf-store query.

The tests keep these properties with exact counters (`Ui::signal_stats`): an idle update runs no flush; a write with N readers sets N properties; a diamond of computed signals runs each one once; an equal write does nothing (crates/renderfi/src/signal_tests.rs). A random test compares the flush with a UI built from nothing, for 5 seeds.

Not done, and why:

- A list function reads the whole list, not one field of it: a change of a field that the function does not name runs it again (the last row of the table costs the same for `title`). The result is the same, so no property is set. Following single fields needs a reader list per field of a list; it waits for a case that needs it.
- A property in a hidden subtree (`display: none`) is still set. The pipeline skips its layout and paint, as for every hidden node. What is not built (rows of a virtual list out of view, the children of a false `<show>`) has no readers.

## A feed of pictures that scrolls: the atlas and its budget (2026-12-02)

`cargo test --release -p rf-vulkan --test feed feed_scroll_costs -- --ignored --nocapture`: 60 pictures of 480 x 270 px in cards of 748 x 422 px, a view of 780 x 1688 px (a phone at two pixels per pixel), text in each card, a small picture that changes in every frame. The feed scrolls down (11.3 px a frame) and back up (41.7 px a frame), twice. The second page is the same under `transform: scale(0.9)`: below a transform the UI records every card of the page in every frame, so the display list holds all 60 pictures and 60 layers.

| The scaled page, second pass down (1110 frames) | Before | After |
|---|---|---|
| Frames with an empty card | 415 | 0 |
| Atlas resets (whole run) | 955 | 0 |
| Sprites made (pictures, glyphs) | 111,840 | 1,110 |
| Bytes uploaded | 19,780 MB | 0.5 MB |
| Most bytes uploaded in a frame | 44.2 MB | 1.1 MB (first pass) |
| Build, median / 95% / worst | 20.6 / 49.4 / 72.2 ms | 0.01 / 0.02 / 0.04 ms |
| GPU frame with read back, median / 95% / worst | 23.9 / 54.6 / 77.1 ms | 0.47 / 0.58 / 1.22 ms |

| The plain page, way back up (301 frames) | Before | After |
|---|---|---|
| Pictures made again | 48 | 0 |
| Bytes uploaded | 58.1 MB | 0.2 MB |
| GPU frame with read back, median / 95% / worst | 0.59 / 2.81 / 3.74 ms | 0.54 / 0.65 / 0.93 ms |

What changed:

- The atlas of glyphs and paths is made new when it is over its budget. Before, the pictures counted for that budget (64 MB for all) and went with it: with more than 64 MB of pictures in a list, every frame started from an empty atlas, made as many pictures as 2 ms allow and left the others empty.
- Pictures have a budget of their own, from the GPU's memory (a sixteenth, 64 MB to 512 MB). A page that this frame or the frame before drew from is never cleared: the pages grow past the budget, and are given up when they were not drawn for ten seconds.
- A picture or a layer that is out of sight is not made.
- A picture that a frame showed a moment ago never waits for the upload budget. A new picture at a place (a node) that showed another picture never waits.

## Mobile GPU pass: counts, shadows, the background, passes, device profiles (2026-12-02)

The question: what does a frame of a phone app cost on the GPU, and what of it is waste on a GPU that draws in tiles (Apple, Mali, Adreno)? First the counts, then the changes that a measurement kept, then the ones it dropped.

### How it was measured

`cargo test --release -p rf-vulkan --test frame_costs -- --ignored --nocapture` (crates/rf-vulkan/tests/frame_costs.rs). Pages of a phone app at 1170 x 2532 px (390 x 844 at three pixels per pixel), drawn offscreen by Vulkan on a Radeon 8060S. Each page scrolls 7.3 px a frame, down and back, 240 frames. The counts are the new fields of `RenderStats`. The GPU time is the GPU's own (its timestamps, the zone `gpu.frame`), the fastest tenth of the frames.

The machine did other work while this ran, and GPU times moved by a factor of 3 between runs. So variants take turns in one process (`RF_COSTS_COMPARE=before,now`), several rounds (`RF_COSTS_ROUNDS=7`), and the best time of each counts. Times of different runs must not be compared with each other. Each change has a switch that draws the old way, so both are measured on the same frames: `set_shadow_holes`, `set_background_clears`, `set_merge_passes` (and `RF_GPU_SHADOW_HOLES`, `RF_GPU_BACKGROUND`, `RF_GPU_MERGE_PASSES`).

The pages: `feed` (60 cards: a picture, two lines of text, a shadow, round corners), `glass` (the feed under two bars with `backdrop-filter: blur(20px)`), `seethrough` (the feed with cards one can see through), `frost` (the feed under a sheet over all of it with `backdrop-filter: blur(3px)`), `text` (120 paragraphs), `settings` (12 groups of 6 rows: an icon, a label, a switch or a value, a line), `opacity` (90 tiles with `opacity: 0.6` and two things in each: a layer each), `opacity1` (150 plain boxes with `opacity: 0.6`).

### What a frame is made of (before the changes)

| page | draw calls | render passes | pipeline binds | copies | instances | overdraw | pool passes (screens) | build | record | GPU |
|---|---|---|---|---|---|---|---|---|---|---|
| feed | 2 | 1 | 2 | 0 | 208 | 3.63 | 0 | 20 µs | 3 µs | 233 µs |
| glass | 19 | 16 | 19 | 2 | 245 | 5.13 | 3.29 | 13 µs | 28 µs | 470 µs |
| seethrough | 9 | 1 | 9 | 0 | 208 | 3.63 | 0 | 20 µs | 7 µs | 278 µs |
| frost | 9 | 7 | 9 | 1 | 215 | 6.23 | 2.43 | 23 µs | 27 µs | 473 µs |
| text | 1 | 1 | 1 | 0 | 1018 | 1.20 | 0 | 81 µs | 3 µs | 100 µs |
| settings | 37 | 1 | 37 | 0 | 290 | 2.97 | 0 | 31 µs | 16 µs | 263 µs |
| opacity | 49 | 25 | 27 | 0 | 191 | 2.85 | 1.03 | 11 µs | 37 µs | 293 µs |
| opacity1 | 1 | 1 | 1 | 0 | 41 | 1.75 | 0 | 4 µs | 2 µs | 105 µs |

"Overdraw": the pixels the quads cover, over the pixels of the target (`GpuRenderer::coverage`). "Pool passes": the pixels of the pool textures that passes draw into, in screens: what a tile GPU loads and stores.

What the counts say:

- **Draw calls were never the cost.** A feed is 2 draw calls and a page of text is 1: every quad is an instance of 48 bytes, clips are a table that the shaders read, and nothing uses a stencil or MSAA. The 37 draw calls of the settings list take 11 to 16 µs to record.
- **The cost is pixels**: 3.6 times the screen for a feed, and the most costly pixels were ones that nobody sees (points 1 and 2 below).
- **Passes come from effects only**: a page without filters, group opacity or backdrops is one pass. A bar of glass is 6 passes of its own (a blur of 20 px at three pixels per pixel: halved four times, then across and down), and it cut the page into passes over the whole screen.
- The showcase, counted without a GPU (`cargo test --release -p showcase --test gpu_counts -- --ignored --nocapture`, 155 demos at 1280 x 820 px): 92 demos have 3 draw calls or fewer and 126 have one pass. The mean is 7.7 draw calls and 3.2 passes. The heaviest: `scrolling/parallax` (136 draw calls, 81 passes, overdraw 23.5), `effects/blend-gallery` (65 passes), `effects/glass` (34 passes).

### What was kept

Each is a commit of its own. Every one leaves the picture the same to the bit: a shared GPU test draws both ways and compares every pixel, and no golden changed.

**1. A shadow under its box is drawn only around the box.** A card with a `box-shadow` was a quad as large as the card that ran the shadow's math (four rows of a Gaussian) for every pixel, and then the card was drawn over it. Now a shadow whose next command is an opaque box is four strips around a hole (four instances; the vertex shader makes each quad from two fields a shadow does not use). A shadow that is cut out under a box one can see through gets the same strips. The hole stays a pixel inside the box, its round corners, its borders and the clip. (A first version forgot the clip: at the edge of a clip the box over the shadow is not opaque. The test found it.)

| GPU time of a frame, shadow as one quad / as strips | scroll | in full |
|---|---|---|
| feed | 290 / 188 µs (-35%) | 300 / 199 µs |
| seethrough | 525 / 332 µs (-37%) | 285 / 163 µs |
| glass | 991 / 867 µs (-12%) | 1068 / 899 µs |
| settings (no large shadow) | 343 / 327 µs | 337 / 343 µs |

Overdraw of the feed: 3.63 to 2.80.

**2. The background of a frame is its clear color.** Nearly every UI starts with an opaque rectangle over all of the window. The target was cleared and then that rectangle wrote every pixel again. Now the frame says that it starts with such a rectangle (`Frame::background`); the renderer clears to its color and leaves it out of its draw call. All 155 demos of the showcase have one.

| GPU time of a frame, background drawn / as the clear color | scroll | in full |
|---|---|---|
| feed | 145 / 102 µs | 148 / 103 µs |
| glass | 326 / 277 µs | 335 / 287 µs |
| text | 86 / 25 µs | 62 / 23 µs |
| settings | 232 / 188 µs | 293 / 200 µs |
| opacity1 | 85 / 49 µs | 135 / 82 µs |

About 40 to 50 µs for every frame of every page, at 3 megapixels on a desktop GPU.

**3. Fewer passes over the page under backdrop filters.** A page with a backdrop filter is drawn into a pool texture, and each backdrop cut that pass in two. The last part was drawn into the texture too, and one more pass copied the texture to the frame. Now what follows the last cut is drawn straight into the frame, over the copy; and a backdrop shares the cut before it when nothing drawn since can touch its region (two bars of glass at the two ends of a page).

| glass | before | now |
|---|---|---|
| render passes | 16 | 14 |
| pool passes (screens) | 3.29 | 1.19 |
| GPU time (best of 12, in turns) | 282 µs | 277 µs |

The time on this GPU is the same: a desktop GPU does not pay for a pass. It was kept for what it takes away on a tile GPU, which loads and stores every tile of a pass: two passes over the whole screen. This is the one change here whose gain in time is not measured.

**4. rf-vulkan: lazily allocated memory for attachments that are never stored** (the multisampled color and the depth of a 3D scene), as Metal's memoryless textures. This GPU has no such memory, so nothing changes here. On a phone it is the memory of the two images: about 44 MB for a scene of 1170 x 1170 px with 4 samples.

Points 1 to 3 together, in one run (`RF_COSTS_COMPARE=before,now`, best of 7, scroll):

| page | GPU time before | now | | render passes | pool passes (screens) |
|---|---|---|---|---|---|
| feed | 233 µs | 105 µs | -55% | 1 | 0 |
| glass | 470 µs | 335 µs | -29% | 16 to 14 | 3.29 to 1.19 |
| seethrough | 278 µs | 101 µs | -64% | 1 | 0 |
| frost | 473 µs | 328 µs | -31% | 7 to 6 | 2.43 to 1.38 |
| text | 100 µs | 54 µs | -46% | 1 | 0 |
| settings | 263 µs | 224 µs | -15% | 1 | 0 |
| opacity | 293 µs | 239 µs | -18% | 25 | 1.03 |
| opacity1 | 105 µs | 65 µs | -38% | 1 | 0 |

The build and record times did not change (the strips are 12 more instances in a feed).

Metal, Direct3D 12 and WebGPU get the same changes: the frame code is shared (`GpuRenderer` over a `Device`), and the one shader change is in `ui.vert`, from which rf-shadergen makes the HLSL, MSL and WGSL. They were type-checked here, not run.

### The CPU renderer: the picture of a shadow

Not a GPU matter, but the same shadow. The CPU renderer worked out the shadow's formula for every pixel of a shadow's picture (the port's `shelf` page: 97 to 127 ms of 178 to 231 ms of raster time were `cpu.shadow`). `shadow::alphas` gives the same numbers to the bit with the work of the border only: the rows between the corners are one row, copied; in a row the pixels far inside the two edges have one value. A test compares it with the formula at every pixel.

| picture of a plain shadow | each pixel | now |
|---|---|---|
| a card of 1100 x 900 px, blur 24 | 30.1 ms | 2.9 ms |
| a book cover of 240 x 340 px, blur 18 | 3.2 ms | 0.8 ms |
| a button of 200 x 60 px, blur 8 | 0.52 ms | 0.23 ms |
| a small box with a wide blur (80 x 80 px, blur 60) | 1.83 ms | 1.87 ms |

Box shadows with a radius per corner or a cut (`box_shadow_image`) are as before: the same idea fits them, it is not done. The `shelf` page itself was not run here.

### Device profiles

docs/device-profiles.md has the table. A renderer picks `low`, `normal` or `high` from the memory of the GPU and of the machine; the profile sets the budgets of pictures, of glyphs and paths and of kept layers, the samples of 3D scenes and the cap on animation frames. (The image cache of the UI picks its own budget from the memory of the device: see "Gap 520" above.) Two knobs change pixels, and both were measured before a profile got them:

| knob | what it does | measured | so |
|---|---|---|---|
| `picture_density: 2` | on a screen with three pixels per pixel a photo is kept with two thirds of its pixels (44% of the memory) and stretched | feed: 141 to 241 µs of GPU time a frame (the stretched picture is drawn by the shader for transforms) | no profile sets it: it is for an app that is short of memory |
| `blur_sigma: 2` | a blur works on a picture halved once more | glass: 385 to 359 µs (scroll) and 280 to 280 µs (in full); frost: 410 to 405 µs; one more pass each | no profile sets it: the passes of a blur are small already |

### Tried or looked at, and not done

| What | Why not |
|---|---|
| Fewer draw calls by batching quads | Already one draw call for all quads that share a pipeline and two textures: instances, not vertices |
| Sorting within a stacking context to avoid pipeline switches (the settings list: 37 binds) | Not built. 37 draw calls with their binds record in 11 to 16 µs, and the GPU time of that page is its pixels. An earlier measurement (`BOXES_TAKE_PLAIN` in `boxes.rs`) found that fewer batches with the larger shader cost 16 to 19% more GPU time |
| Scissor in place of stencil for clips | There is no stencil: clips are numbers in a table that the shaders read |
| Smaller vertex formats | An instance is 48 bytes and a frame writes only the instances that changed (a feed that scrolls: 10 KB a frame) |
| Buffers made new in every frame | None are: the buffers of a frame slot grow to a power of two and stay |
| Load and store of transient attachments | Already `dontCare`, and memoryless on Metal; the lazily allocated memory on Vulkan is point 4 |
| Group opacity without a layer when the content is one shape | Already done above the renderer (the `opacity1` page has no layer). For content of several shapes that do not overlap, drawing with faded colors rounds in another order than a layer: not the same pixels, so not done |
| One texture for many small layers (the `opacity` page: 25 passes for 24 tiles) | Not built: it changes the pool, the cache keys and the steps. It is the next thing to look at for pages with many small layers: 25 passes cost 37 µs to record, and a tile GPU pays for each |
| An opaque box hides what is under it, in general (the card's background under its picture) | Not built. The two cases that cover a whole quad (the shadow, the background) are points 1 and 2 |
| The partial write of the frame's buffers on Metal (`write_frame_part`) | Not done: Metal writes all instances and clips of a frame, about 10 KB for a feed. A copy of that size is under a microsecond |

Found on the way, not changed: a kept layer (group opacity, a filter) counts as changed in every frame, so a frame that draws only its damage draws the box of every such layer again (the counts test sees 17,600 px at rest for one card with `opacity`). An idle app draws no frame, so this costs only while something else animates.

### New counters

`RenderStats` (and the profiler, with these names): `draw_calls` ("draw calls recorded"), `render_passes` ("render passes"), `pipeline_switches` ("pipeline switches"), `texture_binds` ("texture binds"), `layer_copies` ("layer copies"), `instances` ("instances"), `buffer_bytes` ("buffer bytes written"), `layer_bytes` ("layer bytes"). `GpuRenderer::coverage()` measures overdraw.

A harness with no GPU gets the same numbers from `rf_render::gpu::FrameCounter`: it runs the GPU builder on each display list and counts what a renderer would do. The shared GPU test `counts.rs` compares it with the real renderer frame by frame.

## The glass material: what a sheet of glass costs on the GPU (2026-12-04)

The question: `material: liquid-glass` computes refraction, dispersion, a tint, a shade and a highlight for every pixel of a glass, and a glass group does it for all its shapes. What does that cost next to a plain `backdrop-filter`?

### How it is built

- A glass is one effect instance (`KIND_GLASS`) in the open pass. The fragment shader gets the shapes as numbers (a box and four radii each) and computes the signed distance and its direction for the pixel. A group joins the distances of its shapes with a smooth union. No texture is made for the shape or for a displacement.
- The backdrop comes from the plumbing of `Cmd::Backdrop` (`Builder::backdrop_source`): one cut of the pass, one copy, the passes of the blur, and the two textures are kept while nothing behind the glass changes. A change of the glass itself (the light turns, the tint changes) is not a change behind it: the damage tracker knows a glass as a record that only reads.
- A pixel of the rim reads the filtered backdrop three times (dispersion), a pixel of the middle once. What was there before is read only on the edge of the shape.
- The `low` device profile (`ProfileSettings::glass_reduced`): no dispersion, and the blur of the glass with a sigma of 2 texels at most, so it works on a picture halved once more.

### What was measured

`cargo test --release -p rf-vulkan --test effects what_a_glass_costs -- --nocapture`. A window with rows of text and a panel of 800 x 600 logical pixels over it, with `blur(12px) saturate(1.8)`: as a `backdrop-filter`, as a glass, as a glass whose light turns in every frame, and as a glass group of eight shapes in the same box. Drawn offscreen by Vulkan on a Radeon 8060S, the median of 50 frames. "GPU" is the time from the submit until the GPU is done. The machine did other work, and two runs differ by up to 30%: read the rows of one size against each other.

| 1600 x 1000 px | steps | build | GPU | whole frame |
|---|---|---|---|---|
| `backdrop-filter`, filtered in every frame | 7 | 96 µs | 857 µs | 1039 µs |
| `backdrop-filter`, kept | 1 | 103 µs | 322 µs | 479 µs |
| glass, filtered in every frame | 7 | 92 µs | 565 µs | 700 µs |
| glass, kept | 1 | 115 µs | 242 µs | 361 µs |
| glass, kept, the light turns in every frame | 1 | 118 µs | 316 µs | 455 µs |
| glass group of 8 shapes, filtered in every frame | 7 | 104 µs | 628 µs | 763 µs |
| glass group of 8 shapes, kept | 1 | 121 µs | 319 µs | 458 µs |

| 3200 x 2000 px (two pixels per pixel) | steps | build | GPU | whole frame |
|---|---|---|---|---|
| `backdrop-filter`, filtered in every frame | 8 | 116 µs | 1211 µs | 1431 µs |
| `backdrop-filter`, kept | 1 | 132 µs | 448 µs | 597 µs |
| glass, filtered in every frame | 8 | 130 µs | 1199 µs | 1380 µs |
| glass, kept | 1 | 129 µs | 403 µs | 544 µs |
| glass, kept, the light turns in every frame | 1 | 132 µs | 460 µs | 609 µs |
| glass group of 8 shapes, filtered in every frame | 8 | 119 µs | 1241 µs | 1406 µs |
| glass group of 8 shapes, kept | 1 | 135 µs | 524 µs | 669 µs |

### What it says

- A glass costs what a `backdrop-filter` of the same size costs: the same steps, and GPU times inside the noise of the machine. The work of a frame is the blur, not the glass.
- A kept glass is one step: the frame's own pass. A light that turns in every frame keeps it that way, with no copy and no blur.
- Eight shapes in one group cost about 0.1 ms more than one shape at 3200 x 2000 px (eight distances for each of 1.9 million pixels). It is still one instance and one draw call.
- First try: the shader read what was there before for every pixel of the glass. It is needed only on the edge, where the shape covers a part of a pixel; the middle now skips that read (four texels a pixel).

## The network: kept connections and the HTTP cache (2026-12-04)

Before, every HTTP request made a new connection: a new curl handle on Linux, a new WinHTTP session on Windows, a new NSURLSession on Apple. A request paid a TCP handshake and, for https, a TLS handshake (100 to 300 ms on a phone network), and nothing was cached. Now there is one connection layer for the process (`rf_http::stack`) and one HTTP cache (`rf_http::cache`), for rf-net's `fetch` and for the asset loader.

`cargo test --release -p rf-net --test reuse -- --nocapture --test-threads=1`, against the test's own HTTP/1.1 server on 127.0.0.1 (libcurl 8.23). "Before" is the same binary with `RF_HTTP_REUSE=0` (every request on a new connection); three rounds in turns, the median. The server counts the TCP connections it takes.

| case | connections before | after | time before | after |
|---|---|---|---|---|
| 50 requests in a row | 50 | 1 | 4.7 ms | 2.4 ms |
| 100 small requests at once | 100 | 6 | 16.6 ms | 2.5 ms |
| 50 requests at once, each answer after 20 ms | 50 | 6 | 41 ms | 182 ms |
| with 50 ms for each new connection (as a handshake on a real network): 20 requests in a row | 20 | 1 | 1013 ms | 51 ms |
| the same, then 100 requests at once | 100 | 5 more | 202 ms | 51 ms |

The third row is slower on purpose: at most 6 connections go to one HTTP/1.1 host, as in browsers, so 50 answers of 20 ms take nine rounds. Without the limit an app opens 50 connections to one server at once. (The code before this change had 6 worker threads, so it also took 180 ms there, with 50 connections; and for the last row about 850 ms.) To an HTTP/2 host there is no such wait: the requests are streams of one connection.

The cache (`crates/rf-net/tests/cache.rs`): 6 requests for a response with `max-age`: the server sees 1. 5 requests for an API answer with `max-age=0` and an ETag: 1 full answer and 4 times `304`. A picture with `max-age=31536000, immutable`: 1 request, also after a restart with the disk store.

Against the internet (`-- --ignored`, not in the default run; one machine, one evening): `https://www.cloudflare.com/robots.txt` answers with HTTP/2; the first request took 52 to 90 ms, the next on the kept connection 25 to 56 ms, 30 requests at once 47 to 53 ms in two runs and 1.08 s in one (not explained: the server, or a wake-up that was missed; the thread now wakes at least every 200 ms while transfers run). `https://www.google.com/robots.txt`: HTTP/2, 266 ms, then 108 ms, 30 at once 256 ms.

| Switch | What it does |
|---|---|
| `RF_HTTP_REUSE=0` | Every request makes a new connection and closes it (Linux). |
| `RF_HTTP_CACHE=0` | The HTTP cache of the process keeps nothing. |

Not done: a request still parks one worker thread while it waits (up to 32 for a client). The bytes of all requests move on one thread (libcurl's multi handle), but a client with no thread per request needs a transport interface that does not block.

## SVG filter graphs: `filter: url(#id)` (2026-12-04)

How the work was done and where it is.

Done, with tests:

- **Reading a filter** (`crates/rf-svg/src/graph.rs`): `FilterDef::parse` and `resolve` for a box. Every primitive of SVG 1.1 and `feDropShadow`, the filter region, primitive subregions, `filterUnits`, `primitiveUnits`, `color-interpolation-filters`, `in`, `in2`, `result`. Names are read without case.
- **The plan and the CPU definition** (`crates/rf-render/src/filter_graph.rs`): `compile` makes the passes of a graph for one picture, `run` does them on the CPU. `FilterOp::Graph` is a step of a filter list, so a list can mix a graph with `blur()` and the other functions. The CPU renderer runs it for layers and for backdrops.
- **The GPU passes** (`crates/rf-render/src/gpu/layers/graph.rs`, the `FILTERS` part of `shaders/ui.frag`): one pass per step, a new variant of the fragment shader and `PipelineKind::Filter`, so the shader of styled boxes did not grow. The code that reads pool textures is the part `POOL`, shared by `EFFECTS` and `FILTERS`. HLSL, MSL and WGSL are generated; the four backends pick the new variant. Vulkan is tested against the CPU for every primitive (`crates/rf-render/tests/gpu/filter_graph.rs`, 14 tests), and the HLSL passes the same tests through `scripts/check_hlsl_on_vulkan.sh --run`.
- **What is kept**: a plan by graph, size and scale; the pictures of steps that do not read the source (noise, an image, and what is made of them) from frame to frame; a kept layer and a kept backdrop run no step. `BuildStats::filter_passes` and `RenderStats::filter_passes` count the steps (tests: `the_steps_that_do_not_read_the_source_run_once`, `a_kept_layer_runs_its_graph_once`). A glass over content that moves costs one pass per frame for a displacement map, not the noise and the blur again.
- **CSS and the page** (`crates/rf-core/src/effects.rs`, `crates/renderfi/src/svg_filters.rs`): `url(#id)` and `url(file.svg#id)` in `filter` and `backdrop-filter`, the `<filter>` of an inline `<svg>` (also one with `display: none`) or of an SVG that was registered or loaded, `feImage` with a picture of the page or a `data:` URL, the layer's bounds with the filter region, culling with the region. Tests: `crates/renderfi/src/svg_filter_tests.rs` (8 tests).

- **Web probes, compared with Chromium 155** (`crates/renderfi/tests/web_probes/svg-filter-*.rfml`, samples from `chromium --headless=new --screenshot`): a drop shadow (`feDropShadow` and the SVG 1.1 steps), a duotone (sRGB and linearRGB), the goo, liquid glass as a `backdrop-filter` (an `feImage` with a `data:` URL and `feTurbulence` as maps of `feDisplacementMap`, `feSpecularLighting`), and `feImage href="#id"`. Two new checks in `web_probes.rs`: `pixel x y ~ 0xRRGGBB n` and `mean x y w h ~ 0xRRGGBB n`. Soft edges are within 2 to 3 steps per channel of Chromium; the noise of the glass is within 1 to 2 steps in its mean, and most of its pixels are the same.
- **What the comparison found**: an SVG picture of `feImage` was fitted into its rectangle, not stretched with `preserveAspectRatio="none"` (fixed). Chromium runs the filters of an `<svg>` with `display: none` in sRGB, whatever `color-interpolation-filters` says; renderfi keeps the default, linearRGB, as the spec and Firefox do (the probe uses a shown svg of 0 x 0). Chromium does not read the `edgeMode` of `feGaussianBlur`; renderfi does not either.
- **`feImage href="#id"`**: the element of the filter's own document, as a `<use>` of it in the box's user space, moved by `x` and `y` when they are given, with the paint it inherits (`rf_svg::graph::image_element`).
- **Docs**: the row of `docs/parity.md`, the Effects section of `docs/guide/css.md`, the showcase card `effects/svg-filters`.
- **The Cargo feature `svg-filters`** (renderfi and rf-capi, a default; rf-render): with the graphs in, the slim builds were over their limits (hello 5,828,776 bytes against 5,800,000). Without the feature, `rf_render::SVG_FILTERS` is false: a graph does nothing, and its passes, the reading of `<filter>` elements and the shader of the filter steps (Vulkan, Metal) are left out by the linker. Hello is 5.46 MiB (after the merge of master), under its limit. The user space of a box now starts at its corner (it started at the corner of the layer's bounds: userSpaceOnUse regions, lights and noise were off by the region's margin).

Still open: `FillPaint` and `StrokePaint` are transparent; an `feImage` of an element draws no text and does not follow a change of the element; an inline `<svg>` of a sandboxed document does not give its filters; `clip-path` and filters of an SVG file loaded through CSS `url()` share no code yet.
