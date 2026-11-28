# renderfi performance review: what is slow, measured

Date: 2026-11-28. Base: master at dd639054. No production code was changed. New bench code: `crates/renderfi/examples/interact_bench.rs`.

This review does not repeat `2026-11-28-architecture-pass.md`. Where that review named a problem without a number, this one gives the number. Other work that runs today is left out on purpose: view culling with native widgets, `native_sync`, widget polling, the image cache sort, the text cache bound, the global style tables, style sharing, wheel scrolling and upload budgets, renderer frame spikes, the GPU backend trait.

**Evidence marks**

- **[M]** I measured it for this review. The table in section 2 has the conditions.
- **[S]** I found it by sampling: the program was stopped many times and the stack was read (gdb). It says where time goes, as a share.
- **[R]** I read the code at the place named.
- **[I]** I infer it. It is not measured.
- **[D]** The number comes from the project's own documents.

Size of a fix: S is about a day, M is about a week, L is more.

## 1. Summary

The targets are: better than Electron and Flutter on start time, frame time, memory and binary size. Cost must follow what changed. Idle must be zero work. Large UIs must stay smooth at 60 to 240 Hz.

| Target | Result | Evidence |
|---|---|---|
| Start time | Met for small apps. Hello shows its first frame after 25 ms on Vulkan and 7 ms on the CPU renderer. Electron needs 240 ms [D]. The modeler needs 58 ms and the showcase 124 ms. Most of that is avoidable (findings 3, 4, 5, 6). | [M] |
| Idle | Met. 0.6 to 0.8 context switches per second and no CPU time. A wake-up with no change costs 0.1 microseconds in the core. | [M] |
| Frame time, small UI | Met. A hover, a typed key or a slider step costs 50 to 60 microseconds for a form of 1,200 nodes. That is the UI part and the GPU builder, without the GPU driver. | [M] |
| Frame time, large UI | **At risk.** Two passes walk the whole tree on every change. A hover costs 0.4 ms at 11,600 nodes and 1.9 ms at 57,800 nodes, of a 4.2 ms frame at 240 Hz, before the renderer and the app's own work. A window resize costs 10.8 ms at 11,600 nodes: too slow for 120 Hz. | [M] |
| Cost follows change | **Not met** in the display list, in hit testing and in window resize (findings 1, 2, 8). | [M] |
| Zero allocations per frame | **Not met.** 58 to 130 allocations per interactive frame. The GPU builder itself makes none. | [M] |
| Memory | Met for the process: hello is 41 MB resident and 18.7 MB proportional. Electron is 717 MB and 265 MB [D]. Per node it is large: 0.55 KB for a box, 4.3 KB for a text label. I did not measure a browser's nodes. | [M] |
| Binary size | Met: 3.9 to 4.5 MB slim, 13 MB full [D]. About 0.5 MB more can go (finding 11). | [M] |

Flutter is not installed on this machine. I have no Flutter numbers and I give none.

The three cheapest large gains are findings 1, 2 and 4. Each is about a day of work. Together they remove the cost that grows with the tree and one third of the showcase's start.

## 2. Measured numbers

### 2.1 Machine and conditions

- AMD Ryzen AI Max+ 395, 32 threads, 62 GB. Radeon 8060S with the RADV Vulkan driver. Linux 7.2.8, Wayland (Hyprland), a 2560x1440 display at 240 Hz.
- The `release` profile, unless a line says something else.
- Many other jobs ran on the machine. The load average was 2 to 9. I ran each measurement three times or more, with the cases in turns. Tables give the median. Where the spread matters I give the range.
- Windows were opened only by runs that close themselves (`RF_AUTOCLOSE_MS`, `BENCH_MODE`). No input was sent to the desktop.
- Tools: `RF_STARTUP_TRACE`, rf-trace zones, a counting allocator, `/proc` (context switches, CPU time, `smaps`), `RF_MEMORY_LOG`, `nm` and `scripts/bloat.py`, and gdb as a sampling profiler. `perf` is not installed.

### 2.2 Start: process start to the first frame [M]

Nine runs each. Times in milliseconds: median (range).

| App | Renderer | To first frame | Where it goes |
|---|---|---|---|
| hello (`rf-bench-hello`) | Vulkan | 25 (20 to 39) | Vulkan load and device 15 to 26, window system 1.8, first frame 1.9, window 0.8, all UI work 0.5 |
| hello | CPU | 7.1 (6.5 to 8.3) | first frame 2.4 to 2.7, window system 1.7, window 0.8 |
| app shell (`rf-bench-app`, about 1,000 elements) | Vulkan | 33 (28 to 35) | Vulkan 15 to 20, first update 2.35, first frame 2.2, style index 1.3 (built twice), markup 1.1, CSS parse 0.6 |
| showcase | Vulkan | 124 (119 to 132) | style index 43 (93 builds), CSS parse 15 (91 parses), Vulkan 16 to 20, first frame 4.4, updates 5. The app makes 18 `Ui` objects before its first frame |
| showcase | CPU | 110 (107 to 122) | the same without Vulkan |
| modeler | Vulkan | 58 (54 to 62) | first frame 19.3, Vulkan 14 to 17, style index 2.7, first update 2.0, markup 1.6, CSS parse 0.8, about 10 not covered by a span |
| modeler | CPU | 31 (29.5 to 32) | first frame 7.6 |

The time from process start to `main` is about 1 ms in every case. Small in every app: the bundled fonts 0.07 to 0.26 ms (read in place), Vulkan shader modules, layouts and pools 0.24 ms, the first pipeline 0.15 ms (the driver has it in its cache on disk).

**Vulkan alone** [M]. A small C program that only loads Vulkan and makes a device (five runs): 12 to 16 ms in all. The first loader call takes 6.6 to 7.8 ms (it loads the Radeon driver and libLLVM), `vkCreateInstance` 1.2 ms, the list of GPUs 2 to 6 ms, `vkCreateDevice` 0.7 to 2.6 ms. With the NVIDIA driver not left out it takes 144 to 174 ms. Master leaves it out already (`crates/rf-vulkan/src/drivers.rs`), so that problem is gone.

**The modeler's first Vulkan frame** [S]. 30 samples of CPU time inside the first `Renderer::draw`: 77% is in `Sprites::image` (scaling pictures on the CPU), 13% draws paths, 7% draws glyphs, 3% makes the swapchain.

**A new `Ui`** [M] (`interact_bench ui`, median of 30, three runs): 2.7 ms and 44,720 allocations before the first node. `rf_widgets::register` 1.15 ms, the widget stylesheet (26 KB of CSS) 0.76 ms to parse and index, the app's stylesheet 0.39 ms (most of it is the index, built again), `Ui::new` 0.25 ms, the first update 0.09 ms. 5.3 MB of live heap.

### 2.3 Idle [M]

Five seconds without input, two runs each. "Switches" are voluntary context switches per second of all threads.

| App | Switches per s | CPU ms per s | Threads | RSS MB | PSS MB | Private dirty MB |
|---|---|---|---|---|---|---|
| hello, Vulkan | 0.6 to 0.8 | 0 | 5 | 41.2 | 18.8 | 8.0 |
| hello, CPU renderer | 0.6 to 0.8 | 0 | 34 | 19.9 | 14.9 | 6.2 |
| app shell, Vulkan | 0.6 | 0 | 5 | 48.1 | 25.4 | 13.7 |
| form, Vulkan | 0.8 | 0 | 5 | 47.5 | 24.8 | 12.8 |
| modeler, Vulkan | 20.4 (see the note) | 2 to 6 | 6 | 59.2 | 36.4 | 21.9 |
| modeler, CPU renderer | 20.6 (see the note) | 2 to 4 | 35 | 90.0 | 83.5 | 69.5 |
| showcase, Vulkan (it draws every display frame, see finding 12) | 480 | 36 | 6 | 56.8 | 34.1 | 19.5 |
| game HUD, Vulkan (a game) | 240 | 24 | 4 | 44.9 | 22.3 | 11.8 |

Note: the 20 switches per second of the modeler are the test itself. With `RF_AUTOCLOSE_MS` the app polls the clock every 50 ms (`apps/modeler/src/main.rs:194`). Without that variable this timer does not exist.

Where hello's memory is (PSS): the program file 7.0 MB, the Radeon driver 2.6, libLLVM 2.3 (15.4 resident, shared), heap 2.3, other private memory 3.2.

What the engine counts for the modeler (`RF_MEMORY_LOG`): 66.7 MB. GPU images 36.6 MB, the CPU copies of three atlas pages 24.0 MB, GPU buffers 4.4 MB. Nodes, styles, layout, text and the display list are 1.5 MB together.

### 2.4 One frame of an interaction [M]

`interact_bench`: a form in an app shell (labels, text fields, selects, a slider), no window. Median of 120 frames, three runs. Times in microseconds. "GPU builder" is `rf_render::gpu::Builder::build`: it makes the instances for the GPU. The GPU driver is not in these numbers. In the rows with an animation the GPU builder number is the rf-trace zone `gpu.build` (the bench's own column also holds a second display list there, see finding 12).

| Nodes | Interaction | Input | Update | Display list | GPU builder | Sum | Allocations |
|---|---|---|---|---|---|---|---|
| 1,206 | wake, nothing changed | 0 | 0.1 | 0.1 | not needed | 0.2 | 0 |
| 1,206 | hover from row to row | 13.0 | 2.6 | 23.9 | 19.2 | 58.8 | 84 |
| 1,206 | one typed character | 0.9 | 9.6 | 19.5 | 22.4 | 53.0 | 73 |
| 1,206 | slider drag | 0.8 | 6.2 | 18.6 | 22.8 | 48.4 | 58 |
| 1,206 | one element turns (transform animation) | 0 | 1.7 | 19.9 | 22 | 44 | 85 |
| 1,206 | window 1 pixel wider | 0 | 756 | 31.1 | 23.5 | 810 | 5,031 |
| 11,636 | hover | 167 | 3.6 | 211 | 20.4 | 404 | 85 |
| 11,636 | one typed character | 1.1 | 27.6 | 206 | 23.8 | 260 | 75 |
| 11,636 | slider drag | 1.3 | 25.7 | 202 | 24.1 | 254 | 60 |
| 11,636 | one element turns | 0 | 2.6 | 205 | 23 | 231 | 89 |
| 11,636 | window 1 pixel wider | 0 | 10,332 | 426 | 36 | 10,846 | 47,527 |
| 57,826 | hover | 863 | 5.6 | 1,056 | 21.1 | 1,936 | 87 |
| 57,826 | one typed character | 1.7 | 101 | 1,059 | 24.2 | 1,192 | 78 |
| 57,826 | slider drag | 1.6 | 108 | 1,041 | 24.6 | 1,175 | 63 |
| 57,826 | one element turns | 0 | 2.9 | 1,042 | 26 | 1,071 | 95 |
| 57,826 | window 1 pixel wider | 0 | 81,014 | 4,742 | 40 | 85,954 | 313,211 |

The spread of the sum over the three runs was under 6% for 1,206 and 11,636 nodes. At 57,826 nodes one run of three was up to twice as slow (another job took the CPU).

What the table says:

- A wake-up with no change costs nothing. A focused text field costs nothing either: the caret does not blink, `is_animating` is false.
- The GPU builder does not grow with the tree: 19 to 26 microseconds for about 600 instances. What it draws is one batch (one draw call), 2 or 3 clips, and 26 to 32 KB of instance data.
- **The display list grows with the tree for every kind of change**: 19 ns per node.
- **Input grows with the tree for a pointer move**: 15 ns per node.
- The update of a typed character and of a slider step grows a little (2 ns per node). The zone `ui.apply` holds 89 of the 106 microseconds at 57,826 nodes. Sampling puts it in `native_sync` [S], the walk that the architecture pass names. It is being fixed now, so I do not list it.
- A resize lays out every node again: 0.9 to 1.4 microseconds and 4 to 5 allocations per node.

The same with only core nodes (`RF_INTERACT_PLAIN=1`: no select, no slider, 10,039 nodes): hover 368, typed character 232. So the two walks are in the core, not in the widgets.

**The modeler** (`interact_bench modeler`, 1,017 nodes, 1920x1080, times in microseconds) [M]:

| Interaction | Median | Worst | Allocations | Note |
|---|---|---|---|---|
| wake, nothing changed | 4.3 | 8.6 | 51 | the app's `frame` polls its widgets (being fixed) |
| pointer moves over the whole window | 5.4 | 18,300 | 54 | 20% of the frames draw. The worst frame scaled four pictures again |
| click | 72 | 1,430 | 183 | the worst frame drew 24 new sprites |
| only the clock moves | 4.2 | 100 | 51 | |

A drawn frame of the modeler is 1,336 to 1,446 instances in one batch (one draw call), 86 clips, and 74 to 79 KB of instance and clip data written again in full. Its display list has 817 to 909 commands.

### 2.5 Memory per node [M]

`interact_bench memory`: 2,000 items of one kind in a scroll view. Live heap bytes from a counting allocator. "First update" is the time to style and lay out one new item. Every text is new.

| Kind | Nodes per item | Bytes per item | Bytes per node | Load, microseconds | First update, microseconds | Allocations per item |
|---|---|---|---|---|---|---|
| box, no class | 1 | 551 | 551 | 0.2 | 1.1 | 3.1 |
| box, one class | 1 | 584 | 583 | 0.5 | 1.0 | 8.1 |
| text ("Row number 17") | 1 | 4,273 | 4,271 | 0.7 | 11.6 | 71 |
| text field with a placeholder | 1 | 2,063 | 2,062 | 0.6 | 3.1 | 36 |
| button | 2 | 3,196 | 1,597 | 0.7 | 15.2 | 101 |
| checkbox | 4 | 5,249 | 1,312 | 0.4 | 18.5 | 121 |
| slider | 5 | 4,435 | 887 | 0.7 | 8.8 | 80 |
| select with 3 options | 6 | 4,777 | 796 | 2.6 | 8.9 | 113 |
| form row (label and field) | 3 | 5,270 | 1,756 | 1.8 | 9.2 | 96 |

The numbers were the same in all three runs (the allocator counts, it does not sample).

Other benches agree. `load_bench`: a form of 2,385 nodes holds 1,926 bytes per node and 500 cards hold 3,387 bytes per node. `memory_cost`: 20,000 text rows are 56 MB, and one text layout is 1.38 KB.

### 2.6 The existing benches on current master [M]

One run each, with the machine busy. I give them so that later runs can be compared.

| Bench | Result |
|---|---|
| `load_bench` form (2,385 nodes) | ready to paint and painted in 6.6 ms warm and 13.0 ms cold. 2.76 microseconds and 21 allocations per node, warm |
| `load_bench` 500 cards (5,001 nodes) | 12.8 ms warm, 38.4 ms cold. Layout is 5.0 ms warm and 23.2 ms cold |
| `load_bench` popups over 2,408 nodes | select list opens in 201 microseconds (777 allocations), context menu 120, dialog 177 |
| `style_bench` (modeler, 829 nodes) | full restyle and layout 1.57 ms, resize by one pixel 32 microseconds, hover 5.3, click 52 |
| `cpu_bench` modeler at 1080p | full frame 0.93 ms, hover 0.039 ms (worst 1.05), slider drag 0.57 ms with 20% of the window drawn again and 8.7 new fatmap surfaces per frame |
| `cpu_bench` modeler at 4K | full frame 2.2 ms, slider drag 0.86 ms |
| `memory_cost` | 2,000 rows 5.28 MB, 20,000 rows 56 MB, a report takes 84 microseconds and 1.09 ms |
| `thumbnails --bench` (CPU renderer) | first frame 44.7 ms, scroll frames mean 6.2 ms, 95th percentile 14.2, worst 20.1. One JPEG of 1600x1200 decodes in 4.3 ms, and at 150x112 in 2.5 ms |
| rf-audio `bench --quick` | 256 busy tracks: 394 microseconds per callback of a 2,667 budget (14.8%) |
| game HUD `--demo` | game and HUD 0.02 ms, renderer 0.46 ms (99%: 1.49 ms) per frame |

### 2.7 Binary size [M]

`cargo build --profile slim -p slim-builds` with symbols, then `strip`: `slim` is 4.46 MB. (`docs/guide/slim-builds.md` says 4.19 MB. I did not find the reason for the difference.)

| Section | MB |
|---|---|
| `.text` (code) | 2.54 |
| `.rodata` (the font 0.6, the shaders 0.25, tables) | 1.12 |
| `.eh_frame` and its header | 0.46 |
| `.rela.dyn` | 0.17 |
| `.data.rel.ro` | 0.14 |

Code by group in the `hello` binary of that package (`nm`, 2,283 KiB of code in all):

| Group | KiB | In `slim-builds.md` already |
|---|---|---|
| JPEG decoder | 94 | no: the doc calls hello "PNG only" |
| SVG (`rf_svg`) | 112 | yes, as 0.1 MB |
| sorting (`core::slice::sort`, 19 unstable and 17 stable copies) | 117 | only as "spread thinly" |
| hash maps (`hashbrown`, 74 copies of `reserve_rehash`) | 89 | only as "spread thinly" |
| the backtrace printer | 160 | yes |
| CSS parser | 107 | no |
| layers, effects, blur code | 61 | no |
| Wayland backend / X11 backend | 61 / 55 | yes, together |
| asset files | 34 | no |
| D-Bus | 18 | no |

Shader data in every build: the effects fragment shader is 164 KB of the 250 KB (`rf_vulkan::EFFECTS_FRAGMENT_SPIRV`), the transform shader 55 KB, the plain one 14 KB, the 3D mesh shaders 10 KB.

### 2.8 The web [M]

The files in `out/web` of the main checkout, built today at 18:35 with `scripts/test_web.sh` (the `web` profile and `wasm-opt -Oz`). I did not build them myself.

| Build | `app.wasm` | gzip -9 | brotli 11 | code / data | First compile |
|---|---|---|---|---|---|
| events probe | 0.10 MB | 0.04 | 0.04 | 0.08 / 0.01 | under 1 ms |
| hello, font fetched | 2.24 MB | 0.96 | 0.74 | 2.03 / 0.21 | 16 ms |
| hello | 3.96 MB | 1.86 | 1.32 | 2.02 / 1.93 | 13 ms |
| game HUD | 2.93 MB | 1.31 | 1.02 | 2.11 / 0.82 | |
| effects | 4.26 MB | 1.98 | 1.41 | 2.28 / 1.97 | |
| showcase | 5.30 MB | 2.37 | 1.69 | 3.00 / 2.29 | 19 ms |

"First compile" is `new WebAssembly.Module` in Node 26 (V8 14.6) with the fast compiler, all functions at once. With the optimizing compiler only it is 0.49 s for hello and 0.74 s for the showcase. A browser does that work on other threads while the app runs. A real load time needs a browser, and I did not open one.

## 3. Findings, ranked by gain against cost

### 1. The display list computes the ink bounds of the whole tree after every change [M, S, R]

**What.** A frame that changes anything walks every node to build the display list. A hover over one row costs 24 microseconds at 1,206 nodes, 211 at 11,636 and 1,056 at 57,826. A typed character, a slider step and one turning element cost the same. This is 19 ns per node.

**Where.** `crates/renderfi/src/frame.rs:5040` (`ink_of`), `:5178` (the cull test that calls it), `:4065` (`self.epoch += 1`).

**Why.** View culling needs the ink bounds of a subtree: the box around all it draws. The bounds are kept in a table with a stamp, `epoch`. Every update that does any work adds one to `epoch`. Then every entry is old. The first cull test of the next list asks for the bounds of a node near the root, and `ink_of` computes the bounds of every node below it again. Sampling shows it: 100% of the samples of the display list are in `display_list` itself (with `ink_of` built in), `is_kind` (called from `own_ink`, `:5096`) and `Context::node`.

The kept pieces are right: only the changed path is recorded again. The cull test before them is what costs.

**Fix.** Keep the bounds from update to update. When a node is touched (the list `Kept::touched` has these nodes already), clear the bounds of that node and of the nodes above it, up to the first node that clips. Use the stamp only for "drop all".

**Gain.** At 57,826 nodes the display list of a hover goes from 1.06 ms to about 20 to 40 microseconds [I]: the changed path, and one cheap test for each section of the form. A typed character goes from 1.19 ms to about 0.13 ms.

**Size** S. **Risk** low: the test that compares a list from pieces with a full list covers it.

### 2. Hit testing visits every node on every pointer move [M, S, R]

**What.** One pointer move costs 13 microseconds at 1,206 nodes, 167 at 11,636 and 863 at 57,826, before any style changes. That is 15 ns per node.

**Where.** `crates/renderfi/src/frame.rs:5816` (`hit`), the loop over the children at `:5922`.

**Why.** `hit` goes into every child, also when the point is far outside it. Only a node that clips stops the walk (`:5881`). A child can draw outside its parent's box, so the box of the parent cannot be the test. All 37 samples of `Ui::input` were in `hit`.

A mouse reports 1,000 times a second. The platform merges moves, so this runs once per turn of the loop, but that can be once per frame at 240 Hz.

**Fix.** Use the ink bounds of finding 1: when the point is outside the bounds of a subtree, skip it. The bounds already say "unknown" for transforms, effects and placed nodes, and the walk goes in there as today.

**Gain.** A pointer move costs the depth of the tree and the children on the path: a few microseconds at any size.

**Size** S, after finding 1. **Risk** low.

### 3. Pictures are scaled on the CPU, one pixel at a time, with calls into libm [M, S, R]

**What.** 77% of the CPU time of the modeler's first Vulkan frame scales pictures. That frame takes 19.3 ms. Hello's takes 1.9 ms and the app shell's 2.2 ms. In `interact_bench modeler` the first GPU build takes 22 ms: 511 sprites are drawn, the 410 glyphs take 2.0 ms, four scaled pictures take about 18.5 ms. The same four pictures were scaled a second time on the next drawn frame (the 18.3 ms worst frame of the hover row in section 2.4).

**Where.** `crates/rf-render/src/gpu/sprites.rs:459` (`resample`), called from `Sprites::image` at `:267`.

**Why.** [R] The GPU reads sprites texel by texel, so a picture that is shown at another size than its pixels is scaled on the CPU and stored in the atlas at its display size. `resample` does bilinear filtering in `f32`, one channel at a time, and calls `round` four times and `floor` twice per pixel. On plain x86-64 these are calls into libm (`roundf` is 20 to 37% of the samples). It runs on one thread, on the UI thread.

The key of a stored picture is (image, version, width, height) (`:271`). So:

- a new display size makes a new scaled copy: a picture whose box changes with the window is scaled again in every frame of a resize;
- [R] an image whose pixels were replaced once is not kept the first time it is drawn (`steady`, `:282`), so it is scaled twice;
- an image whose pixels change every frame (a video, a 3D view on the CPU path) is scaled every frame.

`interact_bench image` measures these cases one by one, with a picture of 512 x 512 pixels (GPU builder, median of three runs) [M]:

| Shown at | First frame | A frame with no change | A frame after the box got 1 pixel smaller | A frame after the pixels were replaced |
|---|---|---|---|---|
| 256 x 256 | 0.31 ms | 0.1 microseconds | 1.35 ms | 0.13 ms |
| 600 x 600 | 7.25 ms | 0.1 microseconds | 6.8 ms | 7.06 ms |
| 900 x 900 | 16.5 ms | 0.1 microseconds | 15.6 ms | 15.8 ms |

That is 20 ns for each pixel on screen. (At 256 x 256 the first frame and new pixels are cheap: the half-size copy fits as it is.) A picture that fills a 1920x1080 window would take about 41 ms, and one that fills a 4K window about 165 ms [I].

**Fix.** In steps:

1. Make `resample` fast: fixed point, whole pixels, no libm, rows in SIMD or with fatmap's scaler. S.
2. Do not scale at all when the GPU can: upload the picture once at its own size (or at the mip level that fits) and let the shader filter it, as the path for transformed pictures does (`push_filtered_image`, `crates/rf-render/src/gpu/mod.rs:866`). Then a new display size costs nothing. M.
3. Until then, scale large pictures on a worker thread and show the old copy for one frame. S.

**Gain.** The modeler's start goes from 58 ms to about 44 ms. A window resize with a large picture, and a picture that changes every frame, stop costing 7 to 16 ms per frame.

**Size** S for step 1. **Risk** low for step 1 (the picture tests compare pixels: allow a difference of one level).

### 4. Every `set_stylesheet` builds the whole style index again, and each `Ui` parses the same CSS again [M, S, R]

**What.** The showcase spends 43 ms of its 124 ms start in 93 builds of the style index, and 15 ms in 91 parses. The modeler spends 2.7 ms in index builds and 0.8 ms in parsing. The app shell builds its index twice (1.3 ms).

**Where.** `crates/renderfi/src/lib.rs:626` (`put_stylesheet`), `:634` (`rebuild_style_index`), `:707` (`index_styles`), and the clone of every sheet at `:709`.

**Why.** [R] `put_stylesheet` calls `rebuild_style_index` at once. An app that sets five sheets builds the index five times, each time over all the sheets so far. `index_styles` first makes a deep copy of every stylesheet, then drops the copies: sampling a new `Ui` shows 20% of its time in `index_styles`, 9% of it in the copies and 12% in freeing them [S]. Markup with a `<style>` block builds the index once more.

Each `Ui` also parses the widget stylesheet for itself (26 KB, 0.4 to 0.6 ms). The showcase has 18 `Ui` objects with the same five sheets.

**Fix.**

1. Mark the index as old in `put_stylesheet` and build it at the start of the next update (and before any call that reads it). S.
2. Do not copy the sheets: index them by reference, and copy only when a tool has live style edits. S.
3. Keep parsed stylesheets in a process-wide table by a hash of the text, behind an `Arc`. A second `Ui` with the same CSS gets the parsed sheet. S.

**Gain.** Showcase start: about 124 ms to about 75 ms. Modeler: about 2 ms. Every app: one index build per start, not one per sheet. A second window opens about 1 ms sooner.

**Size** S. **Risk** low.

### 5. Vulkan starts on the main thread, before anything else can happen [M]

**What.** Loading Vulkan and making the device takes 15 to 20 ms (12 to 16 ms in a bare C program). That is 60 to 80% of hello's start and 25% of the modeler's. The CPU renderer shows hello's first frame after 7.1 ms.

**Where.** `crates/rf-app/src/lib.rs:874` (`Renderer::new`), `crates/rf-vulkan/src/gpu.rs:180` (`Gpu::new`).

**Why.** The driver costs what it costs: 6.6 to 7.8 ms to load it, 2 to 6 ms to list the GPUs. Nothing in renderfi makes this slower. But the app waits for it: the window system, the window, fonts, CSS, markup and the first update all run before or after it, never beside it.

The architecture pass and `docs/perf-log.md` name this. The new facts are the split above, and how much each app can win.

**Fix.** Start `Gpu::new` on a thread as the first thing in `main` (or in `Platform::new`), and join it when the window needs its surface. The device needs no window. A second step is to show the first frame with the CPU renderer when the device is not ready and the frame is small.

**Gain.** What runs beside the driver is free: hello about 3 ms (25 to about 22), the app shell about 8 ms, the modeler about 14 ms (with finding 3: 58 to about 30), the showcase 16 to 20 ms. With the CPU first frame, hello shows pixels after about 7 ms.

**Size** M. **Risk** medium: the surface must be made on the right thread, and the loader lock in `Gpu::new` must hold.

### 6. Each widget type copies all properties of its base type [M, S, R]

**What.** `rf_widgets::register` takes 1.15 ms for every `Ui`. A `Ui` with the widgets holds 5.3 MB of heap before its first node, in 44,720 allocations. None of them is large: the three largest are 72 KB.

**Where.** `crates/rf-core/src/types.rs:280` to `:284` (`Registry::register`).

**Why.** [R] A new type clones the full property list of its base type (the list of `box` has every style property, each with a name, a default value and a doc string) and then builds a `HashMap` from name to index for it, with the default hasher. About 100 widget types do this. Sampling a new `Ui`: 34% of the time is in `register_type`, 20% in `Vec::clone`, 15% in building that map [S].

**Fix.** Keep one list per type with only its own properties and a link to the base, plus one flat index that is shared when a type adds nothing. Or register the widget types once per process and share the registry between `Ui` objects behind an `Arc`.

**Gain.** About 1.1 ms per `Ui` and most of the 5.3 MB. The showcase holds 18 of them: about 20 ms of its start and tens of MB of heap [I for the memory: I did not measure how much of the 5.3 MB is the registry].

**Size** M. **Risk** low.

### 7. A text label costs 4.3 KB of memory, 11.6 microseconds and 71 allocations the first time [M, S, R]

**What.** A text node with 13 characters holds 4,273 bytes. A plain box holds 551. The first layout of a new text takes 11.6 microseconds and 71 allocations. A box takes 1.1 microseconds and 3. This is why a view loads 2 to 3 times slower the first time (`load_bench` cards: layout 5.0 ms warm, 23.2 ms cold).

**Where.**

- `crates/rf-text/src/layout.rs:262` to `:267` (`KernCache`): a table of 2,048 entries, 32 KB, is made and filled for every layout call.
- `crates/renderfi/src/frame.rs:1459` (`widest_word`): one full layout call per word.
- `crates/rf-text/src/lib.rs:600` (`PositionedGlyph`, 32 bytes) and `:614` (`LineInfo`, 56 bytes).

**Why.** Sampling the first update of 4,000 new texts (75 samples) [S]: 75% is text layout. Inside it, 21% fills the kerning table (`Vec::extend_with` called from `layout`), 20% looks up kerning pairs (the table is new each call, so nothing is ever found in it), 24% is `widest_word`.

Memory [R, I]: every glyph stores its font, size and colour again (32 bytes, where position and glyph number need 8 to 12), the vectors keep their spare capacity, and one text has up to three cache entries, each with a copy of the text in its key.

**Fix.**

1. Keep the kerning table for the thread or in the font collection, not per call. S.
2. Take the widest word from the advances of the unwrapped layout. No extra layout calls. S.
3. Store font, size and colour per run, not per glyph. Shrink the vectors when the layout is done. M: the glyph struct is public.

**Gain.** First layout of a label: 11.6 to about 5 microseconds [I]. Memory per label: 4.3 KB to about 2 KB [I]. A form of 10,000 labels saves about 20 MB.

**Size** S for 1 and 2, M for 3. **Risk** low.

### 8. A window resize lays out every text again and allocates 4 KB per node [M, S]

**What.** One pixel more width costs 0.76 ms at 1,206 nodes, 10.3 ms at 11,636 and 81 ms at 57,826. Per frame it makes 4 to 5 allocations and 4 KB of allocated bytes for each node: 48 MB per frame at 11,636 nodes. A form of 11,636 nodes cannot follow a resize at 120 Hz.

**Where.** `crates/renderfi/src/frame.rs:1496` (`TextCache::layout`), `crates/rf-text/src/layout.rs:278`, `crates/rf-layout/src/algo`.

**Why.** Sampling 45 times [S]: 31% of a resize frame is text layout (`text_layout`, `rf_text::layout::layout`), 31% is flexbox, 4% clears the text cache. A text whose box follows the window (a text field, a label that grows) has the width in its cache key, so each new width misses the cache, and the layout is made again from the characters. The 32 KB kerning table of finding 7 is made for each of them. That is the 4 KB per node.

Everything in this form changes its width, so a full layout pass is right. Laying out the text again is not: a line that fit before and still fits has the same glyphs.

**Fix.** For text on one line (text fields, `nowrap`, any text narrower than its box), leave the box width out of the cache key and place the line by its alignment afterwards. The cache already does this for start-aligned text that fits (`frame.rs:1517`). Extend it to text fields and to the other alignments. With finding 7, step 1, the allocations go too.

**Gain.** About a third of the resize time, and nearly all its allocations [I].

**Size** M. **Risk** low.

### 9. 58 to 130 heap allocations in every interactive frame [M]

**What.** The target is zero in a steady state. Measured per frame: hover 84 to 87, typed character 73 to 78, slider step 58 to 63, one animated element 85 to 130. The bytes grow with the tree: 30 KB per hover frame at 1,206 nodes, 148 KB at 57,826. The modeler makes 51 allocations in a frame where nothing changed, and 183 for a click.

By part (`RF_INTERACT_ALLOCS=1`, 1,206 nodes):

| Interaction | Input | Update | Display list | GPU builder |
|---|---|---|---|---|
| hover | 10 | 14 | 60 | 0 |
| typed character | 10 | 50 | 13 | 0 |
| slider step | 7 | 32 | 12 | 0 |
| one element turns | 0 | 19 | 32 | 0 |

**Where.** [R] The display list: `crates/renderfi/src/kept.rs:346` (`recorded` makes a new `Vec` and a new `Arc` for each piece that is recorded again), `frame.rs:5176` (the walk's stack), `frame.rs:5048` (`ink_of`'s list). Input: `frame.rs:5802` (`paint_order` returns a `Vec`), the action list. The update: the style pass (`StylePass` has several vectors and a map, made new for each update, `frame.rs:4097`).

**Why it matters.** Each allocation is 20 to 50 ns, so 100 of them are 2 to 5 microseconds: small. The risk is the tail: an allocator call can take a lock or ask the system for memory, and that shows as a late frame at 240 Hz.

**Fix.** Keep the scratch vectors in `FrameState` and `Kept` and clear them. Reuse the `Vec` of a piece that is recorded again when no other list holds it. Return iterators or fill a caller's buffer in `paint_order`.

**Gain.** Under 10 allocations per frame, and none that grows with the tree.

**Size** M. **Risk** low.

### 10. Atlas pages are 2048 x 2048 from the first sprite, with a full copy on the CPU [M, R]

**What.** The modeler holds 24 MB of atlas pages on the CPU and the same on the GPU: three pages, 4 MB for a mask page and 16 MB for a colour page. Its nodes, styles, layout, text and display list are 1.5 MB together. GPU images are 36.6 MB in all.

**Where.** `crates/rf-render/src/gpu/atlas.rs:70` to `:73` (`Page::new`: `vec![0; size * size * bytes]`), `crates/rf-render/src/gpu/mod.rs:393` (`page_size: 2048`).

**Why.** [R] Every page has the full size, whatever goes on it, and its pixels stay on the CPU for the life of the page so that changed parts can be uploaded. The CPU copy is not all resident (the system gives zero pages only when they are written), but the GPU texture is.

**Fix.** Start a page at 512 or 1024 and grow it (or add a page) when it is full. Keep only the dirty part on the CPU until it is uploaded, and draw sprites again after a lost device, as an atlas reset does today.

**Gain.** About 20 MB of GPU memory and up to 24 MB of address space in the modeler. A hello with one emoji stops paying 16 MB for it.

**Size** M. **Risk** medium: the page index is in every instance.

### 11. Binary size: 0.5 MB that a slim build does not need [M]

All numbers are from section 2.7. None of them is in `docs/guide/slim-builds.md`, except where the table there says so.

| What | Bytes | Fix | Size |
|---|---|---|---|
| The effects shader is in every build, with the code for layers and blur | 164 KB of data, 61 KB of code | a Cargo feature `effects` (default on). Without it a filter draws nothing and a warning says so | S |
| 36 copies of the sort functions | 117 KB | sort small keys: `sort_unstable_by_key` on a `u64` through one shared function, or one small hand-written sort for short lists | S |
| The hello build of `examples/slim` has the JPEG decoder | 94 KB | hello and slim are in one package, so Cargo gives both the `jpeg` feature. Give hello its own package. The size table then shows the real number | S |
| SVG in a build that shows no SVG | 112 KB | a Cargo feature `svg` (default on) | S |
| 74 copies of the hash map's grow function | 37 KB of 89 | one map type for small keys (`NodeId`, `Atom`, `u64`) used through one non-generic core | M |
| X11 and Wayland together | 116 KB | a feature for each, for apps that ship for one | S |

**Gain.** About 0.5 MB of 4.46 MB for a slim app that uses no effects, no SVG and one window system.

### 12. Animations run at the display's rate, and each frame updates twice [M, S, R]

**What.** The showcase, left alone after its start, makes 480 context switches per second and uses 36 ms of CPU per second: 150 microseconds per frame, 240 times a second. On a 60 Hz display the same screen would use a quarter of that.

Sampling the showcase for 3.5 seconds (90 samples inside `AppWindow::draw`) [S]: 53% of the CPU time is the GPU builder (25% of all is `glyph`: one lookup per glyph of a page with much text), 22% is `ioctl` in the Vulkan submit, 3% is `Ui::update` with its style walk. [I] So a small animation runs on the first demo (I did not check which one), the UI work for it is almost nothing, and the frame costs what it costs because the builder and the driver do the whole window again.

**Where.** `crates/rf-app/src/frame_clock.rs:286` (asks the display for the next frame while `is_animating`), `crates/rf-platform/src/backend/mod.rs:96` to `:103` (`RF_MAX_FPS`, used on macOS only), `crates/rf-app/src/lib.rs:435` and `:1057`.

**Why.** [R] A running CSS animation asks for every frame the display has. There is no cap, except `RF_MAX_FPS` on macOS. A slow spinner or a colour that changes over four seconds does not need 240 frames per second.

[R] Each drawn frame also runs `Ui::update` twice: once in `needs_render` (`lib.rs:435`) and once in `prepare_frame` (`lib.rs:1057`). The second one is not a no-op while something animates: the animated nodes are styled again, and the stamp of finding 1 moves again. `interact_bench` shows the effect: a second `prepare_frame` in the same frame builds the whole display list again while an animation runs, and returns the kept list when nothing animates. For one animated node the extra style pass is 2 to 3 microseconds.

**Fix.** A frame rate cap for animations in the frame clock on every platform (`AppOptions::max_animation_fps`, and `RF_MAX_FPS` everywhere), which input does not obey: a drag still gets every frame. Let `prepare_frame` skip its update when `needs_render` just ran for the same size and time.

**Gain.** An animated screen at 240 Hz costs a quarter (capped at 60) or a half (at 120). One update less per animated frame.

**Size** S. **Risk** low.

### 13. The first frame has no spans, and apps hide time before it [M]

**What.** `RF_STARTUP_TRACE` shows "first frame 19.3 ms" for the modeler and nothing inside it. I had to use a debugger to find finding 3. About 10 ms of the modeler's start and 46 ms of the showcase's are outside every span.

**Where.** `crates/rf-app/src/lib.rs:1021` (the `first frame` span), `crates/rf-render/src/gpu/mod.rs:575`, `crates/rf-vulkan/src/swapchain.rs`.

**Fix.** Add spans: `gpu build`, inside it `sprites: glyphs`, `sprites: paths`, `sprites: pictures`; `swapchain`; `atlas upload`; `submit and present`. Add spans for `Ui::new`, `rf_widgets::register` and `Widgets::new`. Print the time that no span covers. S.

### 14. A JPEG decoded for a thumbnail still costs more than half of a full decode [M, I]

**What.** `thumbnails --bench`: a 1600x1200 JPEG decodes in 4.3 ms. At 150x112 it takes 2.5 ms.

**Where.** `crates/rf-image/src/jpeg.rs`, `crates/rf-image/src/jpeg/idct.rs:109`.

**Why.** [R] The decoder already makes the small picture from the lowest frequencies of each block (1/2, 1/4, 1/8). So the 2.5 ms is mostly not the inverse DCT. [I] What is left is reading the entropy-coded data: every coefficient must be decoded to find the next one, also the ones that are thrown away. I did not profile it.

**Fix.** Profile the decoder at 1/8 first. If the bit reader is the cost: a 64-bit bit buffer and a lookup table that decodes a run and a value in one step, and a skip path that does not store the coefficients that are not used. M.

**Gain.** Not known before the profile.

### 15. The CPU renderer makes one thread per core for a hello window [M]

**What.** Hello on the CPU renderer has 34 threads, and the modeler 35. On Vulkan they have 5 and 6. The modeler on the CPU renderer is 90 MB resident (58 MB of heap), against 59 MB on Vulkan.

**Where.** `crates/renderfi/src/lib.rs:270` (`Ui::new` is `with_threads(0)`: one render worker per core).

**Fix.** Start workers when a frame first has enough pixels to share, and cap them (8 is enough for a window). S. For the memory, the perf log already has the next step (text line pictures).

### 16. The web build grew, and the size table is old [M, D]

**What.** `docs/platforms/web.md` (2026-11-27, without `wasm-opt`) says: hello with the font fetched 1.92 MB, hello 3.76 MB, showcase 4.85 MB. Today's files, with `wasm-opt -Oz`, are 2.24, 3.96 and 5.30 MB. So the code grew by about 10 to 17% in a day, or the builds differ in a way I did not find.

Brotli is 20 to 30% smaller than gzip for these files (hello with the font fetched: 0.74 against 0.96 MB). The doc gives only gzip.

**Fix.** Put the size check of `scripts/check_features.sh size` on the web build too, with limits. Give brotli numbers and serve `.br` in `scripts/serve_web.py`. S.

### 17. `load_bench` hides the cost of new text, and its form is one row [M, R]

**What.** The bench loads the same view several times and reports the median of the "warm" loads. Then every text is in the text cache. A real app loads a view with other text: that is the "cold" column, 2 to 3 times slower. And the form's stylesheet gives no direction to `.form` and `.section` (`crates/renderfi/examples/load_bench.rs:82`). The default direction is a row, so all rows of the form stand side by side on one line that is tens of thousands of pixels wide. A real form is a column.

**Fix.** Put the load number in the text ("Field 17 of load 3") so that warm runs keep the fonts and styles but not the text. Add `flex-direction: column` to `.form` and `.section`, as `interact_bench` has. S.

## 4. Checked and good

These were on the list to measure. They need no work now.

- **Idle.** No timer runs when nothing is animated. A focused text field does not wake the loop. Measured on Wayland only. [R] The Wayland loop sleeps in one `poll` with the caller's timeout and three timers of its own (key repeat, a data transfer, the frame clock), each `None` when not in use (`crates/rf-platform/src/backend/wayland/mod.rs:2892`). The X11 loop (`x11/mod.rs:1402`) and the Windows loop (`windows/mod.rs:277`, `MsgWaitForMultipleObjectsEx`) also wait in one call with that timeout. I found no fixed poll interval in them. The X11, Windows and macOS loops were not run.
- **GPU submission.** One render pass. One draw call for the form and for the modeler (batches split only by atlas page pair, LCD text, transforms and effects). Three descriptor sets are bound per draw (`crates/rf-vulkan/src/lib.rs:670`). No atlas upload in a steady frame. The instance and clip buffers are written in full each drawn frame: 26 to 32 KB for the form, 74 to 79 KB for the modeler. At 240 Hz that is 19 MB per second of `memcpy`, which is nothing.
- **The GPU builder.** It rebuilds everything each frame (architecture pass, 6.6), and that costs 19 to 26 microseconds for 600 instances and about 51 for 1,446. It makes no allocations. In the showcase it is about half of the 150 microseconds of an animated frame (finding 12), so keeping the instances of kept pieces would halve the CPU cost of a small animation in a window with much text. That is worth doing, but after findings 1 to 9: it saves tens of microseconds, and they save hundreds.
- **Driver choice.** Leaving out the NVIDIA driver saves 130 to 160 ms on this machine, and master does it.
- **The mixer.** 256 busy tracks use 15% of the callback budget.
- **wasm compile.** 13 to 19 ms for the first compile. The download is the cost, not the compile.

## 5. Not measured

- Flutter: not installed. Electron: the numbers are from `bench/results/2026-11-27-ryzen-ai-max-395.md` [D], not from today.
- Windows, macOS and X11: every run was on Wayland with RADV.
- GPU time and the time of `vkQueuePresent`: the benches stop at the GPU builder. Another job covers the renderer's late frames.
- A browser load of the web build.
- Frames on a display: no camera, no click-to-pixel latency.

## 6. New bench code

`crates/renderfi/examples/interact_bench.rs` (no window, `cargo run --release -p renderfi --example interact_bench`):

| Arguments | What it measures |
|---|---|
| none, or sizes like `1000 10000 50000`, and case names (`hover`, `type`, `slider`, `spin`, `grow`, `caret`, `wake`, `resize`) | section 2.4: the parts of one frame per interaction and tree size |
| `modeler` | the modeler app: wake, hover, click, clock; the first frame |
| `memory` (and a kind, like `text`) | section 2.5: bytes, first update time and allocations per item |
| `ui` | what a new `Ui` costs |
| `image` | a picture shown at another size: first frame, new box size, new pixels |

Environment: `RF_INTERACT_ZONES=1` prints rf-trace zones per frame, `RF_INTERACT_ALLOCS=1` allocations per part, `RF_INTERACT_PLAIN=1` uses core nodes only, `RF_INTERACT_FRAMES` and `RF_INTERACT_COUNT` make a case long enough to sample with a debugger.

A finding is fixed when its row stops growing with the node count.
