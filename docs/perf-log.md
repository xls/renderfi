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

Commit: "Display list from kept pieces" and the ones after it.

Before, the display list was built in full whenever anything in it
changed (about 0.1 µs per node). Now the commands of a subtree are a list
of their own (a piece) that the list around refers to; a piece is used
again until something in its subtree changes (`crates/renderfi/src/kept.rs`,
DESIGN 2.5).

`RF_PAINT_FLAT=1` (before) against the default (after), same binary:

KEPT_TABLE

Three rules keep the frames where everything changes as fast as before
(each was measured; without them those frames were 10 to 26% slower in
the display list part, because a piece costs an allocation and a copy of
its commands):

| Rule | Scenario | Display list, without the rule | With it |
|---|---|---|---|
| A node that changed for this list gets no piece now (it will likely change again) | Terminal, 50 colors per row, all rows change | 0.566 ms (flat: 0.496 ms) | 0.398 ms (flat: 0.431 ms) |
| The same for a piece made for another offset or opacity (scrolling, fading) | Tree view, template rows: fling frame | 83 µs (flat: 72 µs) | FLING |
| When most of the tree changed, nothing is kept | Timeline: zoom with 16 waveforms | 43 µs (flat: 34 µs) | WAVE |

Tried and dropped: recording a piece that had a size before straight into
a list of that size (to save the copy). It gave about 5% in the display
list part of full-change frames; the first rule above gives more and
makes it unneeded, so the code was removed.

Correctness: `kept_tests.rs` gives a UI random changes of every kind that
can change the picture (tree, styles, text, hover, scrolling, the caret
and the selection, compositions, transforms, transitions and animations,
z-index, sticky and fixed nodes, native widgets that repaint, drawings and
pixels replaced from outside, the scale, tool overlays) and compares the
list of kept pieces with a list made from nothing, command for command,
after every step: 18,000 lists per run, half of them with pieces of very
small subtrees. Taking out one of the "this node changed" marks makes the
test fail within the first cases (tried with two of them).

The test found one old fault that had nothing to do with pieces: when the
app made the text of the edited field shorter, the next key put the caret
back inside the text without asking for a new picture. Fixed in `edit.rs`.
