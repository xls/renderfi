---
name: test-and-debug
description: Test, debug and measure renderfi code and renderfi apps without a window. Use when you write or fix a test, a golden fails, a random test prints a seed, a UI looks wrong or is slow, frames stutter, or you need the profiler, the inspector, the benchmarks or the platform log.
---

# Test and debug

Everything here runs headless. An agent never opens a window, never controls windows, never sends input to the desktop and never uses the real clipboard. The clock is fake. Pictures come from the CPU renderer, which gives the same pixels on every machine.

Read [testing.md](../../../docs/guide/testing.md) and [troubleshooting.md](../../../docs/guide/troubleshooting.md).

## Which tool for which question

| question | tool |
|---|---|
| does the app work as on a phone or a desktop? | `rf_app::testing::AppDriver`: the app's real window path on the headless platform, with an iPhone, an Android or a desktop profile, on a test clock. **The default for an app** |
| do markup, widgets and components do the right thing? | `rf-testkit`'s `TestApp`: find elements, click, type, drag, wait, check. Input goes straight to the `Ui` |
| is a picture the same in every run (for the browser, for a golden)? | `AppDriver::still` with a `Still`: a fixed date, the animations finished or at a time, everything loaded |
| is the layout right? | `ui.dump_tree()`: every box as text |
| does the engine lay out boxes like a browser? | the Web Platform Tests as box checks: `cargo test --release -p renderfi --test wpt` ([README](../../../crates/renderfi/tests/wpt/README.md)) |
| what does a screen reader get? | `ui.dump_accessibility()` |
| does a native widget keep the rules of the engine (Tab, the focus ring, disabled, `user-select`, copy, the cursor)? | `rf_testkit::check_native_widgets`: the checklist for every native type of a `Ui` |
| what was skipped? | `ui.take_warnings()` and `ui.take_errors()` |
| does it still look the same? | a golden: a `.txt` file and a `.hash` file |
| does a page still lay out as in Chromium where a port found a gap? | the web probes: `crates/renderfi/tests/web_probes.rs` |
| does a change keep every incremental path right? | the random tests with `RF_SEED` and `RF_CASES` |
| does a frame do work for what is not on screen? | the guard against hidden work: `hidden_work_tests.rs` |
| why is it slow, where does a frame go? | the profiler, the benches |
| why does a rule not apply? | the inspector, `rf-inspect` |
| what does the window system say? | `RF_PLATFORM_LOG=1`, on the user's machine |

## A headless test

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#first
const FORM: &str = r##"
<box style="flex-direction: column; gap: 8; padding: 12; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .btn { padding: 4 12; background-color: #383b42; border-radius: 4 }
    .btn:hover { background-color: #454953 }
  </style>
  <input id="name" placeholder="Name" on-change="name.changed" style="width: 200"/>
  <checkbox id="agree" on-change="agree">I agree</checkbox>
  <box class="btn" on-click="form.send">Send</box>
</box>"##;

#[test]
fn the_form_sends() {
    // the markup with the widgets, in a 400 x 200 window, the clock at 0
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    app.fill(id("name"), "Ada");
    app.click(role("checkbox").name("I agree"));
    app.expect(id("agree")).checked();
    app.click(text("Send"));
    app.expect_action("form.send");
    app.expect(id("name")).value("Ada");
}
```

## Test an app as a phone runs it

**An app is tested with `rf_app::testing::AppDriver`** (rf-app's feature `test-driver`), not with `TestApp` alone. `TestApp` skips `AppWindow::event`, so bugs of autofill, paste, the keyboard on the screen and touch pass its tests and fail on the phone. The driver runs the app's real window path with an iPhone, an Android or a desktop profile. Its test clock also runs the app's fetches and saves, so a test never sleeps and never races a thread. How to use it, with code: [app-driver.md](app-driver.md).

## Goldens

- A golden is **text and a hash**: `<name>.txt` (the tree, or values) and `<name>.hash` (the pixels). `app.expect_golden(&golden, name)` writes both.
- **Never commit a PNG** or other big data as a golden. Check `git status` before every commit and merge.
- When a golden test fails, the actual output goes to `out/`. Read the text difference first. It says which box or value moved.
- **Never bless without a review.** `RF_BLESS=1` writes the goldens new and compares nothing. Use it only after you looked at the difference and can say why each line changed. Say in the commit message why the goldens changed. A second reviewer looks at the pictures and the differences before a merge.
- Do not change a golden to make a test pass when you did not mean to change the picture. That is a bug in your change.
- The checks by hand in a golden are the protection: each case of `crates/renderfi/tests/css_parity.rs` also asserts a few values, so a golden cannot hold a wrong answer quietly.

## Web probes

When a port reports a gap, add its probe here: the page in `crates/renderfi/tests/web_probes/` and one line in `PROBES` of `crates/renderfi/tests/web_probes.rs`, with Chromium's numbers where they do not depend on the font and relations where they do. Mark it `.open("gap N")` until renderfi is fixed. See "Web probes" in [testing.md](../../../docs/guide/testing.md#web-probes-the-gaps-that-ports-found).

## Random incremental tests

renderfi updates only what changed. The random tests make random changes to a tree and compare the result with a full update from nothing.

```sh
cargo test --release -p renderfi random_changes_match_a_full_update
RF_CASES=5000 cargo test --release -p renderfi random_changes_match_a_full_update    # a long run
RF_SEED=12345 cargo test --release -p renderfi random_changes_match_a_full_update    # the seed a failure printed
```

- A failing test prints its seed. Run it again with `RF_SEED` to get the same case.
- After a change to style, layout, text or the display list, run a long case count once.
- When a random test finds a bug, add the small case as a named test. The seed alone is not a regression test.
- Other random tests: `crates/renderfi/tests/bughunt_ui_fuzz.rs` (`RF_SECONDS`, `RF_ONLY`, `RF_KNOWN`), `crates/renderfi/tests/fuzz_documents.rs`, `crates/rf-layout/src/tests/incremental.rs`.

## The guard against hidden work

A frame costs what is on screen; an idle frame costs nothing. `crates/renderfi/src/hidden_work_tests.rs` builds a random page twice, the second time with many rows more where they do not show (below the fold, outside a clip, `display: none`, far under a transform, closed `details` and `dialog`, hidden tabs, `content-visibility: hidden`), runs the same frames on both (idle, pointer moves, a style change in view, scroll frames, animation frames) and fails when a count grows: nodes styled, laid out and painted, display list commands, pictures placed and decoded, observer checks, hit test visits, GPU draw calls, instances and passes (`FrameCounter`).

```sh
cargo test --release -p renderfi --lib hidden_work                    # 60 cases, the merge gate
RF_CASES=3000 RF_ALL=1 cargo test --release -p renderfi --lib hidden_work   # a long run, every failure
RF_SEED=12345 cargo test --release -p renderfi --lib hidden_work -- --nocapture
```

- A failure prints the seed, every counter that grew and the smallest page that still fails, with its markup. `RF_REDUCE=0` keeps the page as it is, `RF_FRAMES=2,4` looks at some kinds of frames, `RF_HW_TRACE=1` prints each frame drawn.
- Work that grows with what is hidden is a bug: fix it, or add it to `known()` with the place to fix and a seed, and report it. `RF_KNOWN=1` puts the known cases back, to see whether a fix works.
- First rule out the test: a hidden row that is not hidden (a page rule that beats `display: none`), a wider text that widens a column, a picture that came in another frame. Then add the fix with a named test of its own; docs/perf-log.md section 23 lists what it found.

## The profiler

Start an app with `RF_PROFILE=open` (or `RF_TOOLS=1` and Ctrl+Shift+P). The viewer runs inside the app. This is for a person at the machine: an agent uses the benches, the trace zones and the causes below.

**Which markup and which state change made a frame slow.** `ui.frame_report()` after `prepare_frame` gives the frame's work and its causes as text; `ui.recent_frames()` keeps the last 32 frames that did work (`Profiler.getFrames` with `slowest: true` over the inspection protocol). Each list change names the list, the rows put in or taken out, the file and line of the row markup and the nodes it made; each round of signal writes names the first signal and the bindings it set again. In the profiler's flame chart the same list change is the zone `list <file>:<line>`.

```text
frame: 1 updates, 8.36 ms: style 3.52 ms (4002 nodes styled, 3800 nodes made), layout 3.43 ms (2965 laid out), text 1.40 ms; display list 0.22 ms
  list feed.rows: 20 rows put in at 20; the row markup (news.rfml:31) made 3800 nodes, 0 went, in 1.20 ms
```

A page of rows that lands out of view should cost the rows' own boxes, not the nodes in them: give the rows `content-visibility: auto; contain-intrinsic-size: auto <height>`, or use a virtual `repeat` (`crates/renderfi/examples/feed_bench.rs` measures all three forms).

| part of the viewer | what it shows |
|---|---|
| frame gaps | the time from one frame to the next, split in parts: wait, input, update, build, present, other, tools, untraced |
| untraced time | time inside a gap that is in no zone. A large value means code without trace zones takes the time: add zones there |
| frame bars | CPU and GPU time per frame against the 60 and 120 fps budgets |
| slowest frames | the ten slowest frames, kept with their zones. Click one to see its flame chart |
| flame chart | what a frame did, per thread and on the GPU (`ui.style`, `ui.layout`, `ui.text`, `ui.display_list`, `gpu.build`) |
| zone table | the zones added up by name. Sort by "Self" |
| counters | `frame work ms`, `frame slack ms`, `present error ms`, `input latency ms` |

The counters of textures and pictures (GPU renderers). An app reads the same numbers after each frame: `GpuRenderer::render_stats()` gives a `rf_render::gpu::RenderStats`. The names are stable.

| counter in the profiler | field of `RenderStats` | what it counts, per frame |
|---|---|---|
| `atlas uploads` | `uploads` | regions of atlas pages copied to the GPU |
| `atlas bytes` | `upload_bytes` | the bytes of those regions |
| `pictures made` | `pictures_made` | pictures scaled and copied into the atlas |
| `pictures made again` | `pictures_made_again` | of those, the ones the atlas had before and dropped |
| `pictures waiting` | `pictures_waiting` | new pictures left out of the frame (over the upload budget) whose place showed nothing |
| `pictures stood in` | `pictures_stood_in` | new pictures left out of the frame, with a kept copy at another size drawn in their place (also a large picture that is being made in parts) |
| `pictures in parts` | `pictures_in_parts` | of the pictures made, the large ones that were made over some frames, a part in each, and are whole now |
| `picture pages cleared` | `pages_cleared` | atlas pages of pictures cleared for new pictures, or given up |
| `picture bytes cleared` | `bytes_cleared` | the bytes of those pages |
| `atlas pages` | `atlas_pages` | atlas pages now (glyphs, paths, pictures) |
| `atlas size` | `atlas_bytes` | their bytes now; the CPU and the GPU each hold them |
| `picture bytes` | `picture_bytes` | the bytes of the pages of pictures now (`picture_budget` is what they may take) |
| `drawn pixels` | `drawn_pixels` | pixels of the target drawn again (all of them unless the renderer kept the picture of the frame before) |
| `draw calls recorded` | `draw_calls` | draw calls given to the GPU |
| `render passes` | `render_passes` | passes into pool textures (effect layers: group opacity, filters, masks, backdrops), the pass into the frame, passes that filled render targets. 1 without effects. A phone's GPU loads and stores the tiles of each pass: keep it small there |
| `pipeline switches` | `pipeline_switches` | pipelines bound (1 for plain shapes and text) |
| `texture binds` | `texture_binds` | textures bound for draw calls |
| `layer copies` | `layer_copies` | copies between pool textures (the pixels behind a backdrop filter or a blend mode) |
| `glass` | `glass` | sheets of the glass material drawn (`material: liquid-glass`); a glass group is one |
| `instances` | `instances` | quads of the frame |
| `buffer bytes written` | `buffer_bytes` | bytes of instances and clips written to the GPU's buffers (0 when nothing changed) |
| `layer bytes` | `layer_bytes` | bytes of the textures that kept layers hold now |

Without a GPU: `rf_render::gpu::FrameCounter` gives the same `RenderStats` for the same display lists (it runs the GPU builder and counts; it draws nothing). A headless harness makes one, calls `counter.frame(list, fonts, width, height, scale, clear)` after `ui.prepare_frame`, and reads the result. `buffer_bytes` and `upload_bytes` can be a little lower than on a GPU (a backend writes all of a buffer it had to make larger, and puts a few bytes between uploads); `render_passes` has no passes of render targets. `GpuRenderer::coverage()` and `FrameCounter::coverage()` measure overdraw (the pixels the quads cover). `cargo test --release -p rf-vulkan --test frame_costs -- --ignored --nocapture` prints all of this, with CPU and GPU times, for pages of a phone app (`RF_COSTS`, `RF_COSTS_COMPARE`, `RF_COSTS_ROUNDS`).

In a healthy scroll `pictures made again` and `picture pages cleared` stay 0 or rare, and `pictures waiting` goes back to 0 in a few frames. Numbers above 0 in every frame: the picture budget is too small (`BuilderOptions::picture_budget`). `RF_RENDER_LOG=1` prints the budget and a line for each frame that made a picture again.

From a terminal, `rf-inspect profile --frames 120` prints the frame times and the zones that take the most time of an app that serves the protocol; `--save app.rftrace` writes a capture that the viewer loads. For an app on a phone, the same viewer and the same command run on the desktop (`rf-inspect-ui --connect`, `rf-inspect --connect`): read "Remote devices" in [inspecting.md](../../../docs/guide/inspecting.md#remote-devices).

`RF_SHOW_FPS=1` prints frames, missed frames and input to screen time once a second. `RF_STARTUP_TRACE=1` prints where the time to the first frame went. `RF_MEMORY_LOG=1` prints the memory use ([memory.md](../../../docs/guide/memory.md)). The table of symptoms is "Motion stutters, or input feels late" in [troubleshooting.md](../../../docs/guide/troubleshooting.md#motion-stutters-or-input-feels-late).

## The inspector

`RF_TOOLS=1` shows it in the app. For an agent, the inspection protocol does the same from a terminal with no pointer: `rf-inspect` (the package `rf-inspect-cli`) lists apps, reads the tree, the styles of a node and the rule each value comes from, and changes values in the running app. Read "An AI agent drives an app" in [inspecting.md](../../../docs/guide/inspecting.md#an-ai-agent-drives-an-app). The app must be started by the user, or run on the headless platform.

## Benches

All of these run without a window. Run them in release mode, before and after a change to a hot path, and put the numbers in the commit message.

| bench | what it measures | run |
|---|---|---|
| `interact_bench` | one frame of a common interaction (hover, click, type, scroll), by tree size: time per part, allocations, and what the GPU builder made (instances, clips, instances taken from kept pieces and copied into new ones); memory per node | `cargo run --release -p renderfi --example interact_bench` |
| `web_page_bench` | a ported web page (HTML preset, 3,300 nodes: svg icons, cards, a table of flex rows, a repeat, `var()`, `vh`): first update, idle, hover, type, resize, scroll, class toggles, list changes, theme, font; counted work per frame (styled, matched, laid out, measured, shaped, painted, reused, allocations). `RF_WEB_ALLOCS=1` names who allocates, `RF_WEB_ROWS` and `RF_WEB_FEED` make the lists longer | `cargo run --release -p renderfi --example web_page_bench` |
| `scale_bench` | a news feed of N cards with pictures (10 to 400) on a phone screen, flung at 120 Hz: per frame the update and its parts, the display list, the GPU build, nodes painted, commands, allocations, decodes. A scroll frame must cost the same for every N (`RF_SCALE_DOC=1`, `RF_SCALE_DENSITY`, `RF_SCALE_ZONES=1`). `tests/scroll_scale.rs` keeps the counts | `cargo run --release -p renderfi --example scale_bench` |
| `load_bench` | from markup to the first painted frame | `cargo run --release -p renderfi --example load_bench` |
| `memory_pages` | the memory of a big HTML page (about 3,000 and 30,000 nodes): bytes per node, what holds them, how many styles are shared, allocations of frames at rest and of common frames, growth over 1,000 frames, resident memory | `cargo run --release -p renderfi --example memory_pages` |
| `style_bench` | styling and layout of the modeler's markup | `cargo run --release -p renderfi --example style_bench` |
| `virtual_bench` | a list of 100,000 rows: `repeat` with `item-size`, with `virtual`, and real rows with `content-visibility: auto`; first frame, scroll step, jump, splice, nodes, heap | `cargo run --release -p renderfi --example virtual_bench` |
| `tree_bench` | the tree-view with 100,000 items | `cargo run --release -p rf-widgets --example tree_bench` |
| `pointer_bench` | frames and loop time of the showcase while a pretend 1000 Hz mouse moves, on the headless platform | `cargo run --release -p showcase --example pointer_bench` |
| `open_bench` | the first frames of the profiler's viewer after a recording in the background (`RF_BENCH_SECONDS`, `RF_BENCH_ZONES`, `RF_BENCH_WAIT_MS`), drawn offscreen on the GPU | `cargo run --release -p rf-profiler --example open_bench` |
| `parallax_scroll_costs` | the showcase's 3D Parallax demo on Vulkan at 1280x800: at rest, while a wheel scrolls the stage, while the pointer moves, while the app replaces a drawing in every frame; CPU parts, GPU build, record and wait, layers drawn and kept, effect passes, atlas bytes (`BENCH_SIZE=WxH`) | `cargo test --release -p showcase parallax_scroll_costs -- --ignored --nocapture` |
| `hover_costs`, `hit_test_costs` | the showcase on Vulkan: the pointer down the demo list, into the card flip and the cube and out again (also mid-turn); per frame update, display list, GPU build, record and wait (median, 95%, worst), the work counters, layers drawn and kept. `hit_test_costs`: one pointer move over the 3D scenes and the list | `cargo test --release -p showcase --test hover_costs -- --ignored --nocapture` |
| `idle_audit` | every demo of the showcase at rest on the headless loop: the frames drawn in a second, with the nodes styled and laid out | `cargo test --release -p showcase --test idle_loop idle_audit -- --ignored --nocapture` |
| `feed_scroll_costs` | a feed of 60 large pictures at the sizes of a phone (390 x 844 at two pixels per pixel) on Vulkan, scrolled down and back twice: once as a plain page, once scaled (the list then holds every card of the page); frames with an empty card, pictures made, bytes uploaded, time per frame | `cargo test --release -p rf-vulkan --test feed feed_scroll_costs -- --ignored --nocapture` |
| `graph_editor_costs` | the modeler's graph editor with 190 curves (CesiumMan from fatmap's test data) on the GPU: frames at rest, pan, zoom, scrub, hover; CPU parts, instances, draw calls, atlas bytes | `cargo test --release -p modeler graph_editor_costs -- --ignored --nocapture` |
| `memory_with_gltf` | the modeler with a glTF file open (Fox, CesiumMan, DamagedHelmet from fatmap's test data), off screen on the GPU: resident memory and `Ui::memory_usage` by category | `cargo test --release -p modeler memory_with_gltf -- --ignored --nocapture` |
| `tests/memory.rs` of the showcase | the showcase in its real loop on the headless platform: the heap with every demo opened in turn, four rounds, allocations of the loop at rest | `cargo test --release -p showcase --test memory -- --nocapture` |

`docs/perf-log.md` has the history of the numbers. The speed targets are in `docs/ROADMAP.md`, part 6.

## The platform log

`RF_PLATFORM_LOG=1` makes rf-platform print what the window system says: sizes and scales, key codes, input method text, frame events, how the Wayland socket is read. `RF_RENDER_LOG=1` prints what a renderer chose. Ask the user to run the app with them and send the output when a bug is about a real window. `docs/platforms/linux.md`, `docs/platforms/windows.md`, `docs/platforms/macos.md` and `docs/platforms/web.md` say how each backend works.

## Process rules for agents

- No windows, no window control, no synthetic input, no real clipboard.
- Kill only a process that you started, by its id. Never kill by name or pattern.
- Wrap long test runs in `timeout`. A test that hangs is a finding: report it.
- Keep builds small: `-p` for the crate you test, at most a few build jobs.
