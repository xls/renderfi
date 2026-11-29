# renderfi architecture pass: over-engineered and under-engineered parts

Date: 2026-11-28. Base: master at a428ab81. Method: reading code. No code was changed.

This review does not repeat `2026-11-27-architecture.md` or `2026-11-28-c-api-audit.md`. Section 9 says what changed since then and what is still open.

Paths are relative to the repository root. Sizes are `wc -l` counts of Rust source.

**How to read the evidence marks**

- **[V]** I read the code at the place named.
- **[A]** A helper agent read the code and gave the place. I spot-checked the claims marked [A+].
- **[I]** I infer this. It is not measured and not proven by the code alone.
- **[D]** The number comes from the project's own documents (`bench/results`, `docs/guide/slim-builds.md`). I did not measure it.

Nothing in this review was measured by me. I started a slim build for a size table, but it waited behind another session's cargo lock, so all sizes are [D].

Size of a change: S is about a day, M is about a week, L is more.

## 1. Summary

The engine core is strong. The incremental style, layout and display list code is careful and well tested. The C API is generated from one spec and can now run an app. The benchmarks against other toolkits exist.

The problems are of three kinds.

1. **The incremental core has holes at its edges.** The centre follows the change. Several passes around it still walk every node, every native widget or every widget instance. One of them switches view culling off for almost every real app.
2. **The same problem is solved several times.** "Place something by the layout, then lay out again" has at least nine separate solutions. The app loop has four forms. Frame scheduling has six sources. Each language emitter classifies the spec again. Four backends repeat one frame skeleton and four copies of one shader.
3. **The size is in a few very large units.** `frame.rs` is 5907 lines with one struct of 60 fields. `Ui` has more than 320 public methods. `Widgets` has about 30 fields and 34 `impl` blocks. These are not wrong, but every new feature lands in them.

What is over-engineered is small compared with what is under-engineered. The project has few useless abstractions. It has many parallel mechanisms that grew one feature at a time.

### Top 10 changes, ranked by value against cost

| # | Change | Size | Risk | Section |
|---|---|---|---|---|
| 1 | Close the "cost does not follow change" holes: view culling with native widgets and `z-index`, `native_sync`, `native_props`, `Widgets::frame_pass`, the image cache pass | S each, M in all | low | 6.1 to 6.5 |
| 2 | One "settle" step in the core for work that depends on the layout. Remove the nine private re-layout paths | M | medium | 3.1 |
| 3 | Put ownership, lifetime, nullability, callback thread and "may be empty" in the spec. Give rf-gen one shared model. Generate the C function prologue. Guard `native.rs` against panics | M | low | 5.1, 5.2 |
| 4 | Test on real backends in CI: lavapipe, WARP, one macOS runner, and a sync check for `ui.metal`. There is no CI file in the repository today | M | low | 3.6 |
| 5 | One generic way for a widget crate to expose its model and commands to the C API, plus a callback data source. Then timeline, charts, markdown and a 1M-row grid reach scripts without a new C function family each | M to L | medium | 5.3 |
| 6 | Fix the text cache eviction and the grow-only global tables (an animated variable font uses them up) | S | low | 3.3, 3.4 |
| 7 | One app loop. Make `run` + `AppWindow` + `ToolHost` the only path and port the six hand-written loops | M | low | 2.1 |
| 8 | One backend device trait with a shared `record()`, and one shader source | M to L | medium | 8.1, 8.2 |
| 9 | A shared tool kit for native widgets: scroll view with the core's kinetic scroll, visible rows, colours from variables | M | low | 3.2 |
| 10 | Apply the API shape rule to the Rust API and finish it in the C API before more is built on them. Split `frame.rs`, `Ui` and `Widgets` on the same pass | M to L | low, mechanical | 7, 4.3 |

Items 1, 3 (the guard part) and 6 are cheap and fix real defects. Do them first.

## 2. Over-engineered

### 2.1 Four forms of the app loop [V]

**What.** An app can run in four ways:

1. A hand-written loop with `Platform`, `Renderer`, `FrameClock`, `Ui` and the helper functions of rf-app. `apps/nodegraph/src/main.rs:58-125` is about 65 lines of it.
2. `AppWindow` (`crates/rf-app/src/lib.rs:271`), with `event`, `draw`, `draw_profiled`, `timeout`.
3. The `App` trait and `run` (`crates/rf-app/src/run.rs:39-98`).
4. `rfRun` in the C API, which has its own loop over `AppWindow` (`crates/rf-capi/src/app.rs:824`).

`ToolHost` is a fifth piece that each form must wire in by hand (`crates/rf-app/src/tools.rs:36-51`).

**Where it shows.** Six of the thirteen apps and examples use form 1 (modeler, nodegraph, vterm, skins, effects, thumbnails). Only the web examples, showcase and game_hud use `run`. rf-app exports about 30 free helper functions so that form 1 is possible (`map_event`, `follow_material`, `follow_screen`, `apply_appearance`, `update_access`, `cursor_icon`, ... `crates/rf-app/src/lib.rs:1185-1650`).

**Why it matters.** Simplicity and no duplicate code. Each hand-written loop is a place where the tool host, accessibility, the frame clock or the "actions make more actions" loop can be wired wrong. An agent that ports a web app copies one of these loops.

**Change.** Make `run` + `AppWindow` the one path. Put `ToolHost`, accessibility and the action loop inside `AppWindow`. Make `rfRun` call the same `turn` function. Keep the helper functions private. Leave one documented escape for a host that owns the loop (a game engine): `AppWindow::event` and `AppWindow::draw`.

**Size** M. **Risk** low. The modeler loop is 887 lines in `main.rs` and needs care.

### 2.2 Function families and stale names in rf-app [V]

- `Renderer::draw`, `draw_profiled`, `draw_frame` (`lib.rs:1008, 1021, 1039`) and `AppWindow::draw`, `draw_profiled` (`:412, :421`).
- `Renderer::new`, `for_window`, `for_tool_window` (`:888, :926, :948`); `AppWindow::open`, `open_with`, `with_renderer` (`:323, :329, :342`).
- `pub type ProfilerHost = ToolHost` (`lib.rs:102`) is a leftover name. The C API still uses it (`crates/rf-capi/src/app.rs:533`).

**Change.** One `draw(&DrawInfo)` and one `open(&OpenInfo)`. Delete the alias. **Size** S. **Risk** low.

### 2.3 Six sources of "draw again soon" [V]

A loop must combine all of these to sleep the right time:

- `Ui::is_animating` (`crates/renderfi/src/lib.rs:1022`), which already joins four sources: style animations, drag autoscroll, native widget frames, scrolling.
- `Ui::next_frame_in` (`crates/renderfi/src/images.rs:522`): animated images, scroll snap, native widget timers, decodes. It lives in `images.rs` although three of its four inputs are not images.
- `FrameClock::timeout` and `ui_timeout` (`crates/rf-app/src/frame_clock.rs:286, 296`).
- `ToolHost::timeout` (`crates/rf-app/src/tools.rs:460`).
- The FPS overlay's `wake_in` and `idle_due` in thread-local state (`crates/rf-app/src/fps.rs:123-171`).
- `Widgets::frame` returning true ("update again", section 3.1), and C API timers.

**Change.** One `Ui::next_wake() -> Wake { Now, At(time), Never }` that joins every core source. `AppWindow::timeout` adds the clock and the tools. Nothing else is public. **Size** S. **Risk** low.

### 2.4 Three rasterisers and two display list interpreters [A]

`crates/rf-render/src/fatmap.rs` (2108 lines) walks the display list by itself with its own clip and transform stack (lines 558-1364 and 1433-1665). The GPU builder walks it again. `raster.rs` (685 lines) is a third rasteriser for the web and for slim builds.

This is not a mistake: the CPU renderer is the test oracle for the GPU tests, so two interpreters are useful. The cost is that every new command is written twice. Shared parts exist already (`effect_cpu.rs`, `shadow.rs`, `styled.rs`, `glyph.rs`).

**Change.** Share the walk: one function that resolves the command stream to "draw item with resolved clip, transform and opacity", and two sinks (instances, pixels). Do this only when the next command type is added. **Size** M. **Risk** medium: the bit-exact goldens will move.

### 2.5 `spec/renderfi.abi` and `ABI-CHANGES.md` [V]

`spec/renderfi.abi` is 1347 lines and `crates/rf-gen/src/abi.rs` is 176. The owner's rule is "no versioning before 1.0". The manifest is rewritten freely today, so it costs little. The layout checks (C compiler against Rust) are worth keeping. The manifest file in git is noise in every API diff.

**Change.** Keep the layout asserts. Stop committing the manifest until 1.0. **Size** S. **Risk** none.

### 2.6 What looks over-engineered but is not

- **Kept display list pieces** (`crates/renderfi/src/kept.rs`). The rule "a piece is made the second time" is subtle but pays for itself, and the equality test against a full build protects it.
- **`Rare` boxes in `NodeLayout`** (`frame.rs:102`). They keep a plain box small.
- **Cargo features** for decoders and fonts. They are how slim reaches 4.19 MB [D].
- **Crates with zero dependencies** (rf-layout, rf-text, rf-svg, rf-image). They cost two small duplicates: a second Fx hasher (`crates/rf-layout/src/algo/cache.rs:31-70` and `crates/rf-util/src/lib.rs:34`) and two `to_wide` functions (`rf-audio/src/device/windows/com.rs:160`, `rf-platform/src/utf16.rs:9`). That is a fair price.

## 3. Under-engineered

### 3.1 "Place by the layout, then lay out again" has nine private solutions [V, A+]

**What.** Many things need the layout before they can finish: a popup next to its anchor, a tab indicator under its tab, a toolbar that overflows, `@container` rules, `::before`, list markers, virtual lists. Each has its own answer.

In the core, `Ui::update` restarts itself from four places, and `FrameState::update` has a fifth loop:

- missing images: `crates/renderfi/src/lib.rs:952-954`
- virtual lists: `:958-960`
- HTML list markers: `:962-964`
- `::before` and `::after`, up to 4 passes: `:966-969`, `crates/renderfi/src/generated.rs:36`
- `@container`, up to 8 passes: `crates/renderfi/src/frame.rs:3911-3929`, `:1821`

Each restart runs all fifteen pre-passes of `update` again (`lib.rs:913-928`). The limits are separate, so the worst case multiplies.

In rf-widgets [A+]:

- tabs, toolbar, breadcrumbs, segmented: `Widgets::frame` calls `ui.update` up to 3 more times (`crates/rf-widgets/src/widgets/mod.rs:1094-1106`, `FRAME_PASSES` at `:1477`).
- popup, tooltip, dialog, ruler: no loop. `frame` returns true and the app must update again. This is the one-frame lag.
- tree rows: 4 rows of overscan hide the lag (`crates/rf-widgets/src/reuse.rs:13`).
- timeline, markdown, dock: each returns "update again" from its own `frame`.

The clean cases place children inside the native widget's `layout` call: data-grid cells and carousel slides (`crates/rf-widgets/src/datagrid/view.rs:1635`). They have no lag.

**Why it matters.** The owner already found one-frame lag bugs here. Cost does not follow change: one moved tab indicator can cost four full `update` calls. And every new widget invents its own answer.

**Change.** Two small general mechanisms in the core, and then delete the special cases.

1. **Anchored placement as a layout feature.** A node says "place me against node X, on this side, flip when it does not fit". The core resolves it in the place step, in the same frame. This is the CSS anchor positioning model, so it also serves the web porting goal. It removes the popup, tooltip, dialog, indicator and thumb cases.
2. **One settle loop.** A list of "after layout" steps (core and registered) that each return "I changed the tree". `update` runs layout, runs the steps, and repeats while something changed, with one shared limit and one warning when the limit is hit. The steps are the current restart paths: virtual lists, generated content, markers, containers, and one hook for `Widgets`. The restart re-enters at the style step, not at the top of `update`.

**Size** M. **Risk** medium: the order of the steps matters, and the incremental tests must cover the loop.

### 3.2 Native widgets have no shared tool kit [A]

**What.** The hand-painted widgets are data-grid, code-editor, node-graph, carousel, chart, math and five profiler widgets. (Tree view and property grid are node-built with pooled rows. They do not paint by hand.) Each native widget writes its own scrolling, visible row range, scroll bar geometry, hover tooltip and colour table.

- Wheel handler: `crates/rf-widgets/src/code/view.rs:1734-1746` and `datagrid/view.rs:2001-2014`, near identical.
- Bar geometry and hover: `datagrid/view.rs:618-667` and `code/view.rs:1014-1050`.
- `clamp_scroll`, `rows_in_view`, `max_scroll_y`: `datagrid/view.rs:531-605` and `code/view.rs:394-415`.
- Colours from CSS variables: five separate structs (`datagrid/view.rs:205-246`, `code/view.rs:129-177`, nodegraph, `crates/rf-charts/src/widget.rs:96-110`, `crates/rf-profiler/src/widgets.rs:82-96`). Only rf-widgets uses the shared `skin::Kept`.
- The profiler paints its own table (`rf-profiler/src/widgets.rs:501-660`) and does not use the data-grid.
- `DOUBLE_CLICK = 0.4` three times (`datagrid/view.rs:32`, `code/view.rs:69`, `crates/renderfi/src/input.rs:251`).
- Fixed metrics that bypass CSS: profiler `FONT` 11, `TABLE_ROW` 20, `CELL_WIDTH` 176; `MINIMAP_W` 96 (`code/view.rs:62`).

A visible result: native widgets get the raw wheel with no glide or fling (`crates/renderfi/src/native.rs:2202`), so a data grid scrolls differently from a tree view next to it.

**Why it matters.** No duplicate code, and scripts. A script that writes a custom widget through the C API gets none of this and must write it again in every language.

**Change.** A `ScrollView` helper in the core's native widget API: offsets, the core's kinetic scroll, both bars, visible range for fixed and variable rows. Give it a C form (it is a small struct plus three calls). Move `skin::Kept` next to it. Make the profiler table a data-grid. **Size** M. **Risk** low.

### 3.3 The text cache drops everything at 8192 entries [V]

**What.** `TextCache` is keyed by content: the full text bytes and all style numbers (`crates/renderfi/src/frame.rs:1402-1453`). One text can hold three entries: the measure layout, the final layout, and the widest word (`:1458-1483`, `:1496-1536`). The bound is:

```
if self.entries > 8192 { self.map.clear(); self.words.clear(); self.entries = 0; }
```

(`frame.rs:1486-1494`, comment: "simple bound: start over").

**Why it matters.** With three entries per text, about 2700 different visible strings fill the cache. A large grid, a log view or a long form reaches that. Then every later layout clears the cache and lays out the visible text again. The cost appears as a periodic frame spike that no profile of a small app shows [I]. The key also stores each text a second time.

`widest_word` lays out each word with a full `text_layout` call (`:1471-1478`). The first measure of a long paragraph costs one layout per word.

**Change.** Two generations: when the young map is full, drop the old map and swap. An entry that is used moves to the young map. Keep the widest word on the `TextLayout` of the unwrapped measure, not in a second map. **Size** S. **Risk** low.

**Done.** The text cache has two generations with a byte budget (8 MB each). Used entries move to the young one; a full young one drops the old one. The widest word is still a second map, now in the same generations (`frame.rs`, `TextCache`; tests in `cache_tests.rs`).

### 3.4 Process-global tables that only grow, with a silent limit [V]

**What.** Four tables keep style structs `Copy` by storing a number in the style and the data in a global list behind an `RwLock`:

- `TAG_LISTS` and `RARE`: `crates/rf-core/src/style.rs:1120, 1179`
- `MORE_SHADOWS`: `crates/rf-core/src/deco.rs:125`
- `POINT_LISTS`: `crates/renderfi/src/animate.rs:74`

An insert takes the write lock and searches the list from the start (`style.rs:1136-1149`, `:1277-1285`). Nothing is ever removed. At 65535 entries the function returns 0, which means "normal", with no warning.

`font-variation-settings` can be animated (`animate.rs:747`), and each frame's value goes through `tag_list_number` (`style.rs:1262-1263`). So an animated weight axis adds one entry per different value. At 60 frames a second the table is full in about 18 minutes of animation. After that the variable font silently falls back to its default axes, in every `Ui` of the process. [V] for the code path, [I] for the time: I did not run it.

**Why it matters.** Animation friendly, thread safety, and clear warnings. The tables are shared by all contexts, so one document in the sandbox can use up a table for the host app. The linear search under a global write lock is in the style pass.

**Change.** Keep the tables per `Ui`, with reference counts or a sweep when no style uses an entry. For animated values, do not intern: keep the interpolated list on the animation and pass it to the text shaper. Warn once when a table is full. **Size** S to M. **Risk** low.

**Done.** The four tables are one `rf_core::intern::Table` with a hash index. Handles carry a generation. The frame pins the values its box styles and style cache hold, the animator those of its target styles; a sweep drops values nothing pins and nobody used for two seconds. A full table warns once and gives no handle (never another value). `linear()` easings are kept for ever (copies live where no pin reaches). Animations keep text shadows as lists. The tables stay global, not per `Ui`. `tests/style_tables.rs` animates a font axis for an hour.

### 3.5 Node death is found by polling [A, V]

**What.** There is no destroy notice inside Rust. Side tables keyed by `NodeId` clean themselves by asking `ctx.node(n).is_some()`:

- `crates/renderfi/src/frame.rs:4113-4116`: `boxed`, `placing`, `unplaced`, `hidden` are filtered on every relayout.
- `crates/renderfi/src/native.rs:2103-2122`: `native_drop_dead` walks every slot.
- `crates/renderfi/src/inspect.rs:271-281`: sources are pruned at twice the tree size.
- rf-widgets: `widgets/mod.rs:1222`, `pack.rs:233-234`, `tree_view/mod.rs:2028`, `property_grid/mod.rs:1022`.

The ids are generational, so a stale id is safe. The cost is that each table needs its own sweep, and each sweep is O(table), not O(change).

The core already has the list: `tree.detached()` (`frame.rs:4019`, `component.rs:1087`).

**Change.** Expose the detached list of the frame to every subsystem and to `Widgets` as the one way to drop state. Remove the sweeps. **Size** S. **Risk** low.

### 3.6 Bugs that only real machines find [A, V]

**What.** The owner found shader bugs on Windows, variable font bugs, GPU mask bugs and an audio default device bug by hand. The structure explains why.

- There is no CI configuration in the repository (no `.github`, no pipeline file) [V].
- Without a GPU the GPU tests print "SKIPPED" and pass (`crates/rf-render/tests/gpu/common.rs:14-22`).
- D3D12 tests are `#![cfg(windows)]`. Metal tests need an Apple machine. `scripts/check_windows.sh` and `scripts/check-apple.sh` only type-check.
- The shader sync test compares function names, order and constants for GLSL against HLSL and WGSL. It does not compare behaviour, and it does not cover `shaders/msl/ui.metal` at all (`crates/rf-d3d12/tests/shader_sync.rs:92-108`).
- No test checks that the committed `.spv` files match `shaders/ui.frag`.
- WebGPU has no cargo test, only `scripts/test_web.sh`.
- Target pixel readback exists on Vulkan only (`crates/rf-vulkan/src/targets.rs:328-345`), so the other backends cannot even be compared pixel by pixel through one API.

**Why it matters.** Four backends and four shader copies with one tested backend means three untested products.

**Change.**

1. Add CI with three jobs: Linux with lavapipe, Windows with WARP (`RF_D3D12_WARP=1` exists), one macOS runner. Make "SKIPPED" a failure when `RF_REQUIRE_GPU=1`.
2. Add `ui.metal` to the sync test. Add a test that rebuilds the SPIR-V and compares.
3. Implement `request_target_pixels` on D3D12, Metal and WebGPU so that the same pixel tests run on all four.
4. For audio and fonts: a fake device backend and a variable font fixture in the headless tests.

**Size** M. **Risk** low. The owner must provide the runners.

### 3.7 Errors are dropped in three ways [V, A]

- 43 `debug_assert!(r.is_ok())` sites in rf-widgets: a failed core call is silent in a release build [A].
- `Result<_, String>` appears about 50 times in `renderfi` next to the typed `Error` enum (`crates/rf-core/src/error.rs`). The C API cannot map a string to a result code.
- Non-test `unwrap`, `expect` and `panic!` counts: renderfi 146, rf-platform 105, rf-widgets 70, rf-render 60. With the slim profile's `panic = "abort"` each one ends the process.

**Change.** One error type with a code and a message. Replace the `debug_assert!(r.is_ok())` sites with a warning through `Ui::warn`. Audit the unwraps in the paths a document or a script can reach. **Size** M. **Risk** low.

### 3.8 Present and resize [A]

- On Wayland, every frame with a new size calls `wait_idle` before the configure is acknowledged and the frame is presented (`crates/rf-vulkan/src/swapchain.rs:274-281`, set from `crates/rf-app/src/lib.rs:1086`). This is a full GPU stall per resize frame. It is deliberate and documented, and it is chosen by `matches!(RawHandle::Wayland)`.
- A change of a layer pool texture also stalls the GPU on Vulkan and D3D12 (`rf-vulkan/src/layers.rs:45`, `rf-d3d12/src/layers.rs:48`), not on Metal or WebGPU.
- `present_gpu` has two `cfg` bodies. The one that is not Vulkan ignores `wait` (`rf-app/src/lib.rs:1351`).
- The tool overlay is drawn apart only on Vulkan. Other backends clone the whole display list each frame while a tool is open (`rf-app/src/lib.rs:1350-1360`).

**Change.** Move the "present in step with the window" rule behind one backend method (`present(sync: Sync)`), so that rf-app has no `cfg` and no handle match. Replace the pool `wait_idle` with deferred destruction through the existing frame ring. **Size** M. **Risk** medium: resize bugs come back easily.

### 3.9 Threading model [V, A]

The model is simple and honest: a context belongs to one thread, and `Error::WrongThread` says so. Two gaps:

- `rfCreateNode` is `thread=any`, but owner tracking ignores calls from other threads (`crates/rf-capi/src/owner.rs:158`), so those nodes belong to no plugin [A].
- A thread-local `QUEUES` map keyed by context address is never cleared in `rfDestroyContext` (`crates/rf-capi/src/code.rs:24`, `lib.rs:557-576`). A new context at the same address can see old entries [I].

**Change.** Key by a context id, not an address. Track by the owner that is current on the calling thread. **Size** S. **Risk** low.

## 4. Core leanness

### 4.1 What should move out of `crates/renderfi` [V, A]

The core is 46,656 lines in `src`. Its `Cargo.toml` depends on rf-http and rf-bundle without a feature.

| Item | Lines | Only user | Change |
|---|---|---|---|
| `schema.rs` | 664 | property grid | move to rf-widgets, keep `Field::editor` there |
| `placing.rs`, `place_with`, `move_child` | 123+ | carousel | replace by anchored placement (3.1) or move |
| `html.rs` tables and markers | 591 | the HTML preset | already a feature; make it a crate that uses the settle hook (3.1) |
| `sandbox.rs` | 909 | untrusted documents | already a feature; make it a crate on top of an asset and action filter hook |
| `locale/` with dates | 920 | pickers and formatting | move to rf-app-kit or a small crate |
| `assets/http.rs` and the rf-http dependency | | `HttpAssets` | behind a feature; `AssetSource` is the mechanism, HTTP is a capability |
| `memory.rs` log, debug overlay, `Highlight`, `Mark`, `box_model` drawing in `frame.rs:4697-4843` | about 400 | tools | behind the `inspect` feature, or drawn by the tool as an overlay list |
| `set_ime_area`, `selection_changed`, `request_primary_paste` | | code editor | fine: they are general text input hooks |

rf-http and the others are probably removed by the linker when unused [I]. The cost is in compile time and in the size of `Ui`.

### 4.2 Small mechanisms that are missing

Each of these removes special cases in several places.

1. **Anchored placement and one settle loop** (3.1). Removes nine re-layout paths.
2. **A detached-nodes notice** (3.5). Removes six sweeps.
3. **`ScrollView` for native widgets** (3.2). Removes the scroll code of five widgets.
4. **A generic widget command and model interface** (5.3). Removes per-widget C functions.
5. **One `next_wake`** (2.3).
6. **A node-kind index.** `native_sync` walks the whole tree to find new native nodes (6.2), while components use the changed list. One "new nodes of type T" query from the changed list serves native widgets, components, type hooks and the image node set.

### 4.3 The three large units [V, A]

- `crates/renderfi/src/frame.rs`: 5907 lines. `FrameState` has 60 fields (`:494-675`) and one `impl` of 3300 lines. Four functions are over 180 lines: `style_node` 414 (`:3491`), `update_once` 405 (`:3934`), `display_list` 426 (`:5032`), `place` 186 (`:4475`). The file holds the cascade, the layout adapter, text, placement, layers, the display list, hit testing and the debug overlay.
- `Ui` (`crates/renderfi/src/lib.rs:182-253`): about 40 fields, 32 `impl Ui` blocks, more than 320 public methods.
- `Widgets` (`crates/rf-widgets/src/widgets/mod.rs:585-639`): about 30 fields, 34 `impl` blocks, four separate inline-edit slots (`edit`, `rename`, `field`, `grid_edit`) with four `*_ended` polls.

**Why it matters.** `FrameState` uses 9 `FastSet<NodeId>` side sets (`boxed`, `placing`, `lifted`, `fixed`, `declared_fixed`, `sticky`, `inheriting`, `modal_set`, `style_dirty`). Each new CSS feature adds a set and a branch in `update_once`. The invariants between them live in comments.

**Change.** Split by phase, with the data each phase owns: `style` (cascade, sheets, vars), `layout` (adapter, cache, side layouts), `place`, `paint` (display list, kept, layers, ink), `hit`. Pass phase outputs as plain structs. No behaviour change. For `Widgets`: one `InlineEdit` state used by all four cases. **Size** L, but mechanical. **Risk** low with the existing bit-exact tests.

## 5. Script agnosticism

### 5.1 The spec cannot say who owns what [A+]

**What.** The spec model (`crates/rf-gen/src/spec.rs`) expresses parameter direction, lengths, `optional` on parameters, the thread of a function, features and struct types. It cannot express:

- ownership and the destroy function of a handle, or parent and child handles;
- lifetimes: 37 "valid until" or "valid during" phrases are in doc text only;
- nullability of struct fields;
- the thread a callback runs on (`RfWakeFn` and `RfTargetRenderFn` run off the owner thread, by doc text only);
- the free callback that belongs to a user data pointer;
- requests with a later answer (`rfShowFileDialog` and `RF_APP_EVENT_FILES_CHOSEN`);
- which errors a function returns, and what `RF_EMPTY` means for it.

Because of that, the emitters guess:

- The AngelScript emitter decides that a function returns `bool` when its doc text contains "RF_EMPTY" (`crates/rf-gen/src/emit_angelscript.rs:902`) [V].
- It treats a handle as valid only inside a callback when no `rfCreate` function makes it (`:19-22`).
- It has a hand-written skip list of 14 functions (`:74-88`) [V]. Swift has `HAND_WRITTEN = [rfRun, rfNextAppEvent]` (`emit_swift.rs:758`).
- The feature bit of a struct is found by parsing the phrase "feature <name>" in the doc text (`spec.rs:700`).

**Why it matters.** The spec is meant to be the single source of truth. A fact that lives in doc text is not in `api.json`, so an out-of-tree generator for Lua, C# or TypeScript must repeat the guesses. A wrong guess about a lifetime is a crash in a garbage-collected language.

**Change.** Add to the spec: `owner=` and `destroy=` on handles, `lifetime=call|frame|handle|static` on returned pointers and callback arguments, `nullable` on fields, `thread=` on callbacks, `free=` to pair a free callback, `async=<event>` on requests, `empty` on functions that can return `RF_EMPTY`, and `host-only` in place of the skip lists. Emit all of it to `api.json`. **Size** M. **Risk** low: no behaviour changes, only stated facts.

### 5.2 rf-gen has no shared model, and the C side is written by hand [A+]

**What.**

- The emitters are: C 166 lines, JSON 161, Python 186, Rust 264, C++ 597, Swift 891, AngelScript 2175.
- Each one classifies the spec again. Type mapping exists 6 times. String and length pairing 4 times. Two-call detection 3 times (`emit_cpp.rs:443`, `emit_swift.rs:366`, `emit_angelscript.rs:745`). `returns_result` 3 times.
- About 550 lines of the AngelScript emitter are C++ runtime text inside Rust strings (`:1525-2075`).
- Python is a raw ctypes layer: functions keep the C signature with pointer and length (`emit_python.rs:104`). That breaks the "pleasant bindings" rule.
- `crates/rf-capi/src/generated.rs` (4233 lines) holds types, signatures and stubs only. All 259 function bodies are hand-written in 7820 lines. The same prologue is typed by hand: `guard(` about 148 times, `str_arg(` 83, null checks 74, the owner and busy check about 76, sType checks 36.
- `crates/rf-capi/src/native.rs` has 55 exported functions and no `catch_unwind` at all [V: `grep -c` gives 0]. A panic in a painter call from a script crosses the C boundary.

**Why it matters.** A new language costs 600 to 1500 lines today [I], most of it classification that is the same for every language. The hand-typed prologue is where a missing check hides, as `native.rs` shows.

**Change.**

1. One lowering step in rf-gen: spec to a model that already says "method of handle X", "string in", "array out with two calls", "returns bool on empty", "callback with user data and free". Every emitter prints from the model. Put the model in `api.json`.
2. Generate the C entry point: panic guard, thread check, null and sType checks, string conversion. It calls a hand-written safe Rust function with typed arguments. `native.rs` gets the guard for free.
3. Move the AngelScript runtime text to a `.cpp` file that the emitter includes.
4. Give Python the same method layer that C++ and Swift have.

**Done (the guard).** Every exported function starts with `guard` or `guard_or` (`rf-capi/src/lib.rs`): a panic becomes `RF_ERROR_INTERNAL` with its message in rfGetLastError. rf-gen checks it for every function of the spec. The rest of the prologue is still typed by hand.

**Size** M. **Risk** low for 1, 3, 4. Medium for 2: 259 functions move, in steps.

### 5.3 What still forces Rust [A+]

| Area | From C today |
|---|---|
| Tree view, data grid, property grid, dock, code editor, undo, toasts, context menu | model functions exist |
| Node graph, carousel, pickers, basic widgets | markup only |
| Profiler | one flag |
| Inspector | `RF_APP_INSPECTOR_BIT` has no effect yet (`spec/renderfi.rfspec:1981`) |
| Timeline, charts, markdown, math, terminal, audio, HTTP, layout editor, inspection endpoint | not reachable: rf-capi does not link them |
| Custom widget (measure, paint, events, access, parts) | yes, 11 callbacks |
| Markup component | yes |
| Rust `Composite` widget (`crates/rf-widgets/src/widgets/composite.rs`) | no C form |
| Virtual data source for a grid | no. `GridSource` exists in Rust (`crates/rf-widgets/src/datagrid/source.rs:412`) [V]. C has only `rfDataGridSetData`, which copies all rows |

**The structural problem.** Each widget that reaches C gets its own function family in rf-capi: 8 for the tree, 8 for the grid, 7 for the dock, 11 for the code editor, and seven separate event pump functions. Adding the timeline this way means another family, a new dependency of rf-capi, and new code in every emitter. That does not scale to "any widget crate, any language", and it makes rf-capi depend on every optional crate.

**Change.** One generic interface that a widget crate registers itself into:

- **Commands.** `rfWidgetCall(node, command, pArgs, argCount, pResult)` with the existing `RfValue`. The widget type declares its commands with argument types in the reflection data, so a generator can still emit typed methods (`grid.setCell(...)`) from `api.json`.
- **Events.** One `rfNextWidgetEvent(node, pEvent)` with a name and values, in place of the seven pumps.
- **Data source.** One callback table (`rowCount`, `cell`, `setCell`, `childCount` for trees) that maps onto `GridSource` and the tree model.
- **Registration.** `rfEnableExtension("timeline")` loads a crate's types, commands and style, so rf-capi links optional crates by feature without new functions.

Keep the typed functions that exist only as generated wrappers over this.

**Size** M for the mechanism and the grid source, L to port all widgets. **Risk** medium: it is the largest API decision left before 1.0.

### 5.4 Plugin owners have holes [A]

`crates/rf-capi/src/owner.rs` tracks nine kinds of resource. Not tracked: `rfAddSvg` (while `rfSetImage` is), data and lists, language tables, sandbox documents, undo steps, LSP clients, toasts, windows, tree and grid models, and function pointers given to `rfSetNodesDestroyedCallback`, `rfSetTargetRenderer` and the wake callback.

The last group is the dangerous one. After a plugin is unloaded, the host still holds a pointer into its code.

**Change.** With 5.1 in place, the spec says which functions create or register something. Then tracking is generated, not typed at 15 call sites. **Size** S after 5.1. **Risk** low.

## 6. Performance architecture

The numbers in `bench/results/2026-11-27-ryzen-ai-max-395.md` are good [D]: 0.21 ms per key in a 100,000-line editor, 0.70 ms for 500 moving cards, no CPU when idle. The findings below are about cases those seven scenarios do not cover.

### 6.1 View culling is off in almost every real app [V]

`crates/renderfi/src/frame.rs:5094`:

```
let cull = self.paint_root.is_none() && !layered && !self.spaces && native.is_none();
```

`layered` is true when any node has `z-index`, `position: fixed` or sticky lifting (`:5083`). `native` is `Some` when any native widget instance exists (`crates/renderfi/src/native.rs:1712-1715`).

So one data grid, one code editor, one chart or one `z-index` anywhere in the window switches off culling for the whole tree. A long list in a scroll container then records every row, not the visible ones. Kept pieces soften this for static content. A scrolling list is exactly the case where pieces do not hold (`kept.rs`: "below a scroll container whose offset changed").

Web apps ported from React use `z-index` and `position: fixed` on almost every page. [I] for the size of the effect: not measured.

**Change.** Cull per subtree, not per frame: skip culling only inside a lifted node, a 3D space or a native widget's children, and keep it everywhere else. **Size** S to M. **Risk** medium: the reasons for the exclusions (ink bounds of lifted nodes) need tests.

**Done.** Culling stays on with native widgets, 3D and lifted nodes. Only the lifted nodes and the nodes above them (`lift_path`) are always visited.

### 6.2 `native_sync` walks the whole tree on every structural change [V]

`crates/renderfi/src/native.rs:1997-2012`: when `layout_version` changed, the loop is `for n in self.ctx.tree().iter()` to find nodes that have no widget yet. Adding one row to a 50,000-node tree visits 50,000 nodes. The component pass next to it uses `tree.changed()` (`crates/renderfi/src/component.rs:1077`) and is correct.

**Change.** Use the changed list. **Size** S. **Risk** low.

**Done.** `native_adopt` uses the changed and detached lists of the tree, and runs again before styling for nodes the hooks made. `Ui::destroy` drops only the widgets of the removed nodes.

### 6.3 `native_props` compares every native widget on every paint change [V]

`crates/renderfi/src/native.rs:2125-2134`: when `paint_version` changed, the loop visits every slot and compares its saved property list with the node's. Each slot also keeps a full copy of the node's properties (made in `native_create`, `:2065`), which doubles their memory for native widgets.

**Change.** Take the changed nodes from the tree's list and ask the tree which properties changed (rf-core already has `track_changes` and `take_changes`, `crates/rf-core/src/context.rs:218-232`). Drop the copy. **Size** S. **Risk** low.

**Done** (first half). Only native widgets whose node is in the changed list are compared. The copy of the properties stays: `take_changes` has one reader, the widgets.

### 6.4 `Widgets::frame_pass` polls every instance every frame [A+]

`crates/rf-widgets/src/widgets/mod.rs:1111-1154` [V]: `rulers_frame`, `trees_frame`, `prop_grids_frame`, `pack_frame`, `dialogs_frame`, `toasts_frame`, `grid_frame` and three `*_ended` polls run on each call. Each ruler builds a `format!` key per frame (`ruler.rs:183`). Each tree reads CSS variables and allocates strings per frame (`tree_view/mod.rs:938-976`) [A].

The property sync beside it is change-driven and good (`sync_changed`, `:1212-1289`).

**Change.** Drive these steps from the settle hook of 3.1 with the list of nodes whose box changed. **Size** M, together with 3.1. **Risk** low.

**Done** (without the settle hook). Rulers sync only when their range, width or value changed; tree-views that are idle skip their frame while `Ui::paint_state` is the same; toolbar, tab, breadcrumb and segment placement is skipped while the paint state is the same.

### 6.5 Smaller per-frame costs [V]

- `image_cache_pass` (`crates/renderfi/src/image_cache.rs:330-345`): on any restyle or relayout it copies and sorts all image nodes and computes the screen box of each. It should look at `image_touched` plus the nodes in a moved scroll container.
- `sync_virtual` (`crates/renderfi/src/data.rs:362-396`): every update, for every virtual list, walks up to the scroll container. It should run when a scroll offset or a box changed.
- `build_layers` (`crates/renderfi/src/frame.rs:4351-4388`): every update that changes anything sorts all lifted nodes into tree order and walks each one's ancestors. With many `z-index` nodes that is O(lifted x depth) per frame.
- The re-style list is built with `depth_under` per marked node and a sort (`frame.rs:4052-4055`). Fine for small changes.

**Done** (`image_cache_pass`). After a style change the pass runs only when a transform moved boxes; the sorted node list is kept until the set changes.

Each is S and low risk.

### 6.5b What cannot be seen costs nothing per frame (added after the review)

**Done.** One test says that nothing of a subtree can be seen: `FrameState::unseen` (`Ui::can_be_seen`). A node at or above it is `display: none`, or it is `visibility: hidden` without children, or all it draws is outside the window or outside a box above it that clips. The last part is the test the display list culls with, and it says "can be seen" where the display list does not cull (a transform, a layer, a `z-index`, 3D).

- Moving nodes (transitions, keyframes) that cannot be seen sleep (`FrameState::sleep_pass`): the style pass leaves them alone, and they do not keep `Ui::is_animating` true. Their clocks run on. A change of the view (a layout, a scroll offset, the window size, a transform, clip or `visibility` above a sleeping node) wakes those that show, in the same update. A node whose motion can bring it into view (a transform, a layout property, a custom property) does not sleep, unless a node above it is `display: none`.
- The ink bounds for culling are kept between frames (`ink_sync`, from the work on hit tests): before, every update with a style change found them again for every culled subtree.
- Native widgets that ask for a frame while they cannot be seen get it when they show again (`frames_asleep`). Timers (`request_tick`) are not held back.
- Rulers and tree-views that cannot be seen do not build their parts.
- Accessibility already left out `display: none`, hidden and cut-off nodes, and it runs only with a screen reader. Not changed.

Numbers (`cargo test --release -p renderfi --test unseen -- --ignored --nocapture`): a UI of 300 nodes with a spinner, plus 22500 nodes out of sight, 1000 of them animated. A frame was 640 to 1100 us and is 9 to 30 us; the UI without the subtree takes 9 us. The 28 us are the display list's walk over 2500 culled children of one box (about 7 ns each).

### 6.6 The GPU side keeps nothing between frames [A]

`Builder::build` clears instances, clips and batches and walks the whole display list every frame (`crates/rf-render/src/gpu/mod.rs:591-618`). Every backend writes the full instance and clip buffers again (`rf-vulkan/src/lib.rs:603-604`, `rf-d3d12/src/renderer.rs:420-421`, `rf-metal/src/lib.rs:440-441`, `rf-webgpu/src/renderer.rs:343-345`). There is no damage scissor on the GPU path, so a blinking caret redraws the whole window.

The display list already has kept pieces (`Cmd::List`). The builder does not use them.

**Why it matters.** "Cost follows change" stops at the display list. For 500 cards this is 0.70 ms [D]. For 50,000 visible instances it is a full rebuild and upload per caret blink [I]. It also costs battery: the whole frame is shaded again.

**Change.** In two steps.

1. Cache the instances of each kept piece by piece id. A reused piece is a `memcpy` of its instances with an offset fix. **Size** M.
2. Use the existing `damage.rs` (1287 lines, today used by the CPU renderer) to set a scissor and keep the old swapchain content where the platform allows it. **Size** M. **Risk** medium: buffer age differs per platform.

**Done** (2026-11-29). Step 1: the builder keeps the instances, clip entries and batches of each kept piece and copies them (`rf-render/src/gpu/keep.rs`); the frame is equal to the byte. Step 2: the builder finds the damage from the instances of two frames, and the Vulkan backend keeps the picture of each window image, draws only the damage and writes only the changed bytes of its buffers. Direct3D 12, Metal and WebGPU still draw in full (three device calls are missing there). DESIGN 4.4, perf-log 6.

Also [A]: a blurred layer that is not cached costs 3 + levels render passes, each with one draw (`crates/rf-render/src/gpu/layers.rs:624-647`). Small per-frame allocations remain at `boxes.rs:104` (a stops `Vec` per styled box) and `mod.rs:779, 787` (paint and stroke clones per path).

### 6.7 Start time [D]

Start is 32 to 49 ms with one Vulkan driver and 190 to 210 ms when the loader finds a second driver. The CPU renderer shows a frame in 7 to 26 ms. The bench document already names the fix: show the first frame on the CPU while Vulkan starts on a thread. This is still open and is the largest start time gain. On Windows and macOS, shaders are compiled at start unless the `.cso` or `.metallib` feature is on [A]; make the precompiled form the default for release profiles. **Size** M. **Risk** medium.

### 6.8 Binary size: from 4.19 MB to under 3 MB [D, I]

The slim build is 4.19 MB: about 2.3 MB of code, 0.6 MB font, 0.25 MB Vulkan shaders, 0.4 MB unwinding tables (`docs/guide/slim-builds.md:71-80`).

Structural options, with my estimates [I]:

| Change | Saves |
|---|---|
| Make the bundled font optional in slim and use system fonts, or ship a Latin subset of Noto Sans | 0.5 MB |
| Compress the SPIR-V with the inflate code that PNG already links, or build the four fragment variants from one module with specialisation constants | 0.15 to 0.2 MB |
| Generate the C prologue (5.2) and shrink generic code: 259 hand-written entry points and many `HashMap` types each make their own copies | 0.1 MB in the C library |
| Split `Ui`: features that are compiled out today still leave fields and call sites in `update` | small |
| Unwinding tables need a nightly `build-std`; not available on stable | 0.4 MB, blocked |

The first two reach about 3.5 MB. Reaching 3 MB on stable Rust needs the standard library share (0.5 MB) to go down, which means fewer `HashMap` and sort instantiations in the core. `scripts/bloat.py` shows the copies per generic function. I did not run it.

## 7. API design

### 7.1 The Rust API does not follow the shape rule [V]

`Ui` has more than 320 public methods. Families:

- Images, load: `load_image`, `load_image_async`, `load_image_file`, `load_image_file_async`.
- Images, settings: `set_image_budget`, `set_image_prefetch`, `set_image_preview_size`, `set_image_threads`, `set_image_time_slice`, `set_max_image_pixels`. Scrolling already does this right with one `set_scroll_config`.
- Markup: `load_markup`, `load_markup_as`, `load_markup_file`, `load_file`, `load_document`, `reload_markup`.
- Render: `render`, `render_into`, `render_changes_into`, `render_over`, `render_to_image`, `render_to_target`, `render_node_to_target`.
- Languages: 14 methods from `add_language_file` to `use_language`.
- Rich text fields: `field_html`, `field_rich_text`, `field_set_color`, `field_set_link`, `field_style`, `field_toggle_style`, `set_field_html`.
- Clocks: `set_time`, `use_real_time`, `set_present_time`, `now`.

**Change.** Group by sub-object with an info struct: `ui.images().load(&ImageSource)`, `ui.images().configure(&ImageConfig)`, `ui.load(&Document)`, `ui.render(&RenderInfo)`, `ui.languages()`, `ui.field(node)`. That also splits the `Ui` struct (4.3). **Size** M. **Risk** low before 1.0.

### 7.2 The C API follows the rule in part [A]

Only about 9 of 259 functions take a `const Rf...Info*`. Families that remain:

- 7 window setters (title, size, min size, position, visible, fullscreen, material): one `rfSetWindowState(window, &RfWindowState)`.
- 7 context setters (debug overlay, mode, colour scheme, subpixel order, text contrast, clipboard keys, image budget): one `rfConfigure`.
- 6 memory and file pairs (`rfLoadMarkup` and `rfLoadMarkupFile`, and so on): one `RfSource { kind, data, length }`.
- 5 tree navigation functions: one `rfGetRelative(node, RF_RELATIVE_PARENT...)`.
- 7 event pumps: one (5.3).
- 4 image sources: `rfAddSvg`, `rfSetImage`, `rfLoadImage`, `rfSetDrawing`.
- `rfUndo` and `rfRedo`; `rfGetText` and `rfGetTextContent`; `rfSetData` and `rfSetList`.

### 7.3 Naming is not regular [A]

- Word order: `rfSetWindowTitle`, `rfDataGridSetData`, `rfFocusWindow`.
- The two-call list shape uses three verbs: Enumerate, Get, `rfQuerySelectorAll`.
- Lookup uses three: `rfFindType`, `rfGetNodeById`, `rfQuerySelector`.
- Start and stop use seven pairs: Create/Destroy, Add/Remove, Set/Cancel, Show/Dismiss, Load/Unload, `rfEnableWidgets` against `rfCodeEditorRegister`, `rfDockAttach`.
- `rfDestroyContext`, `rfDestroyApp` and `rfDestroyWindow` return nothing. The other destroy functions return `RfResult`.

**Change.** Write the naming rule in the spec header and let rf-gen refuse names that break it: `rf<Verb><Object><Detail>`, a fixed verb list, Enumerate for every two-call list. **Size** S for the check, M for the renames. **Risk** none before 1.0.

### 7.4 One word, two meanings [A]

"Part" means the description of a native widget's insides for the inspector (`crates/renderfi/src/parts.rs:1-22`) and also a CSS `::part` child node of a node-built widget. An agent that reads the docs will mix them. Rename the first to "region" or "inspect item". **Size** S.

### 7.5 Things that will hurt at 1.0

- `Action` events that the engine does not know arrive as `RF_ACTION_EMIT` with a name string. Typed events per widget need the reflection of 5.3.
- `Value` has ten variants (`crates/rf-core/src/value.rs:137`) and no list or map. Model data (`set_data`, `set_list`) goes through a second system. One of them will have to grow.
- Markup, the Rust API and the C API each have their own way to say "this image": a `src` attribute, `set_image` or `load_image`, and four C functions.

## 8. Duplication

### 8.1 Four backends repeat one frame skeleton [A]

The shared builder is good: all four backends call the same helpers of `crates/rf-render/src/gpu/`. What repeats is the driver code around it.

| Logic | Vulkan | D3D12 | Metal | WebGPU |
|---|---|---|---|---|
| `record()` skeleton | `rf-vulkan/src/lib.rs:520-684` | `rf-d3d12/src/renderer.rs:350-502` | `rf-metal/src/lib.rs:390-509` | `rf-webgpu/src/renderer.rs:310-414` |
| `upload_atlas` | `lib.rs:728-785` | `renderer.rs:523-586` | `lib.rs:527-568` | `renderer.rs:418-446` |
| target methods | `targets.rs:237-383` | `targets.rs:186-280` | `targets.rs:80-143` | `targets.rs:69-134` |
| `RenderTargets` forwarding | `targets.rs:492-525` | `targets.rs:374-400` | `targets.rs:215-240` | `targets.rs:172-197` |

`gpu/backend.rs` (1560 lines) contains no trait. It is a helper library of about 78 functions. The `Renderer` trait has 3 methods and rf-app does not use it for dispatch: it picks the backend with a `cfg` type alias (`crates/rf-app/src/lib.rs:107-114`).

Because each backend owns its `record()`, features drift: target readback, the present hook and the separate tool overlay are Vulkan only. WebGPU has no LCD text, no 3D scenes and one mip level.

**Change.** A `Device` trait with about 15 primitive operations: create and write buffer, create texture, upload rows, begin pass, set pipeline, draw, copy, read back, present. One shared `record()`, `upload_atlas`, target table and `RenderTargets` implementation in rf-render that are generic over `Device`. Backends shrink to the primitives and the swapchain. A feature then exists on all backends or on none. **Size** M to L. **Risk** medium: Vulkan is the tested one, so port it first and keep the pixel tests green.

**Done.** `rf_render::gpu::GpuRenderer<D>` (`gpu/renderer.rs`) holds the shared state and records every frame; the `Device` trait (`gpu/device.rs`) is what each backend implements. `VulkanRenderer`, `D3d12Renderer`, `MetalRenderer` and `WebGpuRenderer` are `GpuRenderer` over their device. Target read-back, the present hook and the tool overlay with its own GPU zone now exist on all four (WebGPU reads target pixels back through mapped buffers; it still has no LCD text, no 3D scenes and one mip level). `gpu/renderer_tests.rs` tests the frame code with a device that writes down its calls.

### 8.2 One shader, written four times [A]

| Language | UI fragment | UI vertex |
|---|---|---|
| GLSL (master) | `shaders/ui.frag` 836 lines | 122 |
| HLSL | `shaders/hlsl/ui.ps.hlsl` 958 | 164 |
| MSL | `shaders/msl/ui.metal` 957 (both stages) | |
| WGSL | `shaders/wgsl/ui.frag.wgsl` 897 | 142 |

About 3900 lines for about 960 lines of logic. Every effect is typed four times, and three of the four cannot be tested on the developer's machine. This is where "shaders on Windows" came from.

**Change.** The rule "no crates.io" excludes naga and SPIRV-Cross. Two options that fit:

1. **A small translator in rf-gen** from the GLSL master to HLSL, MSL and WGSL. The UI shader uses a small subset: scalar and vector maths, a few builtins, no loops over textures. HLSL and MSL are close to a token rewrite. WGSL needs a real parser for declarations. **Size** L.
2. **A shared function body file** with macros for types and builtins (`vec2`, `mix`, `fract`), included by GLSL, HLSL and MSL through their preprocessors, with a thin entry file per language. WGSL stays hand-written but is checked by the sync test. **Size** M.

Option 2 first. It removes two of the three copies.

**Done (option 1, in its own crate).** `crates/rf-shadergen` reads the GLSL
master (`shaders/ui.vert`, `shaders/ui.frag`) and writes the HLSL, MSL and
WGSL UI shaders, which stay checked in (`cargo run -p rf-shadergen`;
`-- --check` and `cargo test -p rf-shadergen` fail when they are stale). It
has no dependencies. The GLSL is kept to a part the translator knows (see
the head of its lib.rs); the Vulkan pictures did not change. The 3D shaders
(mesh3d) are still translated by hand.

### 8.3 rf-gen emitters

See 5.2: six type mappings, four string pairings, three two-call detections.

### 8.4 Crate graph oddities [V]

- rf-charts depends on rf-timeline, which depends on rf-widgets. It uses `TimeAxis` and `nice_step` only (`crates/rf-charts/src/ticks.rs:3`, `widget.rs:9`). A chart user compiles the timeline and all widgets.
- rf-profiler depends on rf-widgets and rf-timeline for the same `TimeAxis` (`crates/rf-profiler/src/flame.rs:16`, `model.rs:5`).

**Change.** Move `TimeAxis` and `nice_step` to rf-util or a 300-line `rf-axis` crate. **Size** S. **Risk** none.

### 8.5 Small duplicates

- `alpha()` three times: `rf-widgets/src/skin.rs:262`, `rf-charts/src/widget.rs:116`, `rf-profiler/src/widgets.rs:99` [A].
- Painted tooltips three times: charts, profiler, code editor [A].
- `crc32` in `rf-image/src/png_encode.rs:119`; `inflate` wrapped again in `rf-term/src/graphics/mod.rs:463`; `base64` in `rf-svg/src/build.rs:428` and `rf-util/src/json.rs:429` [V].

## 9. What changed since the earlier reviews

I checked that the code exists. I did not check that it works.

| Earlier item | State now |
|---|---|
| C API cannot run an app | done: `crates/rf-capi/src/app.rs`, `rfRun`, windows |
| Tree reads and reflection in C | done: `reads.rs`, 17 functions |
| One inspection protocol | done: `crates/rf-inspect` (5647 lines), `tools/rf-inspect` |
| Harden the ABI | done, and now more than the "no versioning" rule needs (2.5) |
| Frame clock and render thread | done: `rf-app/src/frame_clock.rs`, `render_thread.rs` |
| Keep paint per node, add layers | done for the display list (`kept.rs`, `layers.rs`). Open for the GPU instances (6.6) |
| Web compatibility layer | done: `html.rs`, shorthands. Not reviewed here |
| Text stack | bidi and emoji are features now. Not reviewed here |
| Open the GPU to a host engine | partly: `PresentHook`, Vulkan only |
| Components and composite widgets through C | markup components yes. `Composite` has no C form |
| Benchmarks against others | done: `bench/`, results for five toolkits |
| C audit: timeline | open |
| C audit: inspector switch, drag out, notifications, target readback | open |
| C audit: skin presets | done: `rfSetSkin` |

## 10. Limits of this review

- I read `crates/renderfi` (`lib.rs`, `frame.rs`, `native.rs`, `kept.rs`, `component.rs`, `image_cache.rs`, `data.rs`, `inspect.rs`), `crates/rf-app`, `crates/rf-core` (tree, value, style tables, error), the text cache, the crate manifests and the app loops myself.
- The render backends, rf-capi with rf-gen, and rf-widgets were read by three helper agents. I checked these of their claims in the code: the RF_EMPTY rule and the skip list in the AngelScript emitter, the missing panic guard in `native.rs`, the `GridSource` trait and the lack of a C data source, the function count of the spec (259), and `Widgets::frame` with `frame_pass`. The other [A] items are not checked by me.
- Two premises of the task were wrong, and the review follows the code: tree view and property grid are node-built, and `parts.rs` describes native widgets to the inspector and paints nothing.
- Not reviewed: rf-platform's backends in detail, rf-text shaping, rf-markup's parser, rf-audio, rf-image, rf-svg, rf-term, rf-lsp, the security sandbox rules, and the accessibility bridges.
- No benchmark, test or build result in this document is mine.
