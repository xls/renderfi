# renderfi architecture review

Date: 2026-11-27. Branch: master (9986748). Method: reading code and docs only. Nothing was built or run, so every speed number below is the project's own number from `docs/DESIGN.md`, not mine. Binary sizes are from files already in `target/release`.

Paths are relative to `/home/thomas/Development/github/renderfi`.

## 1. Summary

The core is good. The retained tree, the change lists, the incremental layout with bit-exact tests, the one shared GPU builder, the spec-driven C API and the headless test kit are the right base, and they are better tested than most UI engines at this age.

The weak side is everything around the core that the goals depend on:

- **The C API cannot make a real app.** It has no window, no GPU renderer, no widgets from `rf-widgets`, and no way to read the tree. Only Rust is first-class today. This blocks goals 2, 3, 4, 10, 11 and 12 at once.
- **There is no inspection protocol.** The test driver is in-process Rust only. Goals 4, 5 and 9 need one protocol over a socket.
- **The web-porting distance is large.** The CSS subset has no shorthands, no `z-index`, no `em`/`rem`, no `margin-left`. The default `display` is `flex`, not `block`. There are no HTML element names.
- **The text stack stops at simple left-to-right scripts.** The C text API is already being shaped around that.
- **Frames are paced by timers, on one thread, with a blocking present.** That is fine at 60 Hz with small trees. It is the wrong base for 240 Hz, for sharing a GPU queue with a game engine, and for low input latency.
- **"Faster than Electron and Flutter" is not measured.** The benches measure renderfi against its own past. No competitor was run.

The ten most important changes are in section 4. The first four are about the API and are cheap now and very expensive after a 1.0.

## 2. Verdict per requirement

Scale: strong / OK / weak / missing.

### 2.1 Performance: OK (strong inside the core, unproven against others)

Evidence:
- `crates/rf-core/src/tree.rs`: `Tree::changed` and `Tree::detached` list the changed nodes. A frame does not walk the tree.
- `crates/renderfi/src/frame.rs` (`FrameState::update`): style, layout and text are kept per node. `sheets` keeps the cascade result, so a change no selector can see skips matching.
- `crates/rf-layout/src/algo/cache.rs`: results are cached by exact constraint bits, with relayout boundaries. `crates/rf-layout/src/tests/incremental.rs` and `crates/renderfi/src/incremental_tests.rs` compare incremental and full results.
- `crates/rf-render/src/gpu/mod.rs`: one instanced-quad stream, SDF shapes, normally one draw call. Two fragment shader variants so that transforms cost nothing when unused.
- `crates/rf-app/src/lib.rs` (`AppWindow::draw`, `timeout`): an idle window does not draw and the loop sleeps in `wait_events(None)`.
- Sizes found in `target/release`: `nodegraph` 5.5 MB, `multiwindow` 7.8 MB, `modeler` 10.6 MB, `librenderfi_c.so` 5.3 MB. Not stripped, and the workspace has no `[profile.release]` settings (`Cargo.toml` only sets `profile.dev`).

Pros:
- Cost follows the change, not the tree size, for style, layout and text.
- Idle really is zero work in the code path I read.
- No crates, direct Vulkan, small binary: cold start should be far below Electron.

Cons and risks:
- **The display list is built again in full** whenever anything it shows changed (`FrameState::display_list`, frame.rs line 2128). DESIGN.md says so too (about 0.1 µs per node). Then the GPU builder makes all instances again and uploads them. At 50k visible nodes that is several ms per animated frame.
- **No layers.** Opacity is multiplied into each colour (`with_opacity(...)` in `display_list`). So a half-transparent group with overlapping children looks different from CSS, and there is no place to hang blur, masks or blend modes later.
- **No damage regions and no partial present.** Every drawn frame repaints the whole window. Fine on a desktop GPU, bad for battery and for the CPU fallback.
- **One thread does everything**, including `vkAcquireNextImageKHR` with an infinite timeout and `vkQueuePresentKHR` in FIFO mode (`crates/rf-vulkan/src/swapchain.rs` lines 169, 199, 276). The UI thread can block for up to a frame.
- **Animation is paced by a timer**: 8 ms in `AppWindow::timeout`, 4 ms in `apps/modeler/src/main.rs` line 128. Not by the compositor's frame callback or presentation feedback. Animation time is the wake time, not the time the frame will be shown.
- **DESIGN.md §2.3 says "inside a frame the work is parallel".** It is not. `crates/renderfi/src/pool.rs` is used only for image decoding and HTTP. Style, layout, paint and atlas rasterization run on the owner thread. The same sentence is in `docs/guide/app-loop.md`. This is a doc bug.
- **Memory per node is not measured.** `NodeLayout` (frame.rs line 43) holds a full `ComputedStyle` by value. `rf_layout::Style` alone has about 30 fields and two `Vec`s for grid tracks. With `Node`, its property `Vec`, the `Sheet`, the layout cache slot and the variables, I estimate 1 to 1.5 KB per node. That is browser level, not better. Virtual lists hide it for now.
- Targets differ between docs: ROADMAP says cold start under 50 ms, DESIGN.md §8 says under 150 ms.

Against others: per-interaction CPU numbers in DESIGN.md (0.01 to 0.3 ms) are in the range of Slint and well under Chromium. Flutter and Chromium both have a raster thread and retained layers, so they win on large animated scenes until renderfi has the same. Qt Quick has a render thread and a scene graph with batching. egui rebuilds everything each frame, so renderfi should win on idle and on big trees.

### 2.2 Clean, stable C API: OK in shape, weak in coverage

Evidence:
- `spec/renderfi.rfspec` (1344 lines) drives `crates/rf-gen` (C, C++, Python, Rust, JSON emitters). `rf_check_signatures!` checks `crates/rf-capi` against it at compile time.
- Threads are marked per function (`free`/`any`/`owner`). Panics stop at the boundary (`guard`, `crates/rf-capi/src/lib.rs` line 183).
- The generic design (`rfSetProperty(node, atom, value)`) keeps the function count small.

Pros:
- One source of truth. Binding rules are enforced by the generator.
- Generational `u64` node handles. Stale handles give errors.
- Re-entrant calls are refused (`RF_ERROR_BUSY`) or queued, not undefined.

Cons and risks:
- **No window and no GPU from C.** `docs/guide/c-and-bindings.md` line 46: "From C you render to a PNG". `rf-capi` depends only on `renderfi` and `rf-trace`, not on `rf-app`, `rf-platform`, `rf-vulkan` or `rf-widgets`.
- **No widgets from C.** Same file, line 45: select, slider, dock, tree view, data grid are Rust crates and are not registered in a C context.
- **No tree reads.** There is no parent, children, root, find-by-id, selector query, hit test or computed style in the header. Only `rfGetProperty`, `rfGetLayout` and two text dumps.
- **Most structs cannot grow.** Only 6 structs have `sType`/`pNext`. `RfInputEvent`, `RfAction`, `RfWidgetEvent`, `RfWidgetState`, `RfTextStyle`, `RfTextLine`, `RfValue`, `RfPropertyDesc` and `RfPropertyField` are plain. Adding touch pressure, a pointer id or a timestamp to `RfInputEvent` later breaks the ABI.
- `RfInputEvent` has no timestamp, no pointer id, no pointer kind (mouse, touch, pen). These are needed for touch, for gestures and for latency work.
- The version is 0.1.0 and the "stable" promise has no test yet (no ABI dump compared in CI).

### 2.3 Simple to use: OK for Rust, weak elsewhere

Pros: markup plus CSS plus named actions is easy to explain. Strict errors with line and column (`docs/guide/css.md` lines 81-85). `ui.add(parent, "box", "css text")` is short.

Cons:
- The app writes its own event loop (`apps/modeler/src/main.rs`, the two-window example in `docs/guide/app-loop.md`). There is no `run(app)` that hides timeouts, wake-ups, draw order and popups. Each app repeats the timer logic and gets it slightly different (4 ms versus 8 ms).
- `Widgets`, `Dock`, the profiler and the `Ui` are separate objects that the app must call in the right order.
- The actions model (poll `rfNextAction`, match on strings) is simple, but a big app ends in one large `match` on names. No handler registration per node exists.

### 2.4 AI friendly: OK in process, missing for a running app

Evidence: `Ui::dump_tree`, `dump_accessibility`, `docs/api.json` and `rfGetSchemaJson`, headless PNG on fatmap, `crates/rf-testkit` (locators by css, role, text and id; actions; waits; goldens; a recorder).

Pros: an agent that writes Rust tests has a full loop: build UI, act, read the tree as text, compare a picture. The CPU renderer gives the same pixels everywhere.

Cons:
- No way to attach to a **running** app. No socket, no protocol (I found no listener in any crate apart from tests and platform code).
- The test kit is Rust only. A Python or C app, or a script host, cannot use it.
- Errors for unsupported CSS are good, but an AI that writes web CSS will hit them all the time (see 2.8).

### 2.5 Reflective: OK for types, weak for the live tree

Evidence: `crates/rf-core/src/types.rs` (`TypeInfo`, `PropertyInfo` with kind, default, flags, doc, category, enum keywords), `rfEnumerateTypes`, `rfGetTypeInfo`, `rfGetPropertyInfo`. Registered types are equal to built-in ones.

Missing:
- Tree walking from C (see 2.2).
- Which properties are **set** on a node, and the **computed** value with its origin (which rule, which sheet, which line). `Ui::computed` exists in Rust (`crates/renderfi/src/query.rs`) but not the origin.
- Events and actions are not reflected. DESIGN.md §2.2 says "every node type, property, event and command is described at runtime". Only types and properties are. The `on-*` handlers are plain string properties.
- Value kinds are few: no list, no struct, no gradient, no transform as a typed value (`transform` and `box-shadow` are strings). Tools must parse strings again.

### 2.6 Animation friendly: OK

Evidence: `crates/renderfi/src/animate.rs` (transitions on typed computed values, cubic-bezier, steps), `@keyframes`, `auto` size transitions, transform blending. Only animating nodes are restyled (frame.rs line 1682). `Cmd::PushTransform { animating }` reuses glyph sprites while a transform changes. `crates/rf-timeline` is a real sequencer widget.

Cons:
- Timer pacing and a 125 to 250 Hz wake-up are not a frame clock. At 240 Hz the 4 ms timer is about one frame; jitter will show.
- An opacity or transform animation still rebuilds the whole display list and all GPU instances.
- No Web Animations style API: no way to start, pause, seek or reverse an animation from code, and no "animation finished" action that I could find. Timeline-style apps need that.
- `transform-origin` does not animate; no `matrix`, `skew` or 3D.
- No scroll physics yet (ROADMAP: planned).

### 2.7 CSS and SVG: weak

CSS evidence: `docs/guide/css.md` lines 69, 175, 254-271, 438-461; the property list in the spec (lines 1164-1262).

- Selectors: no `+`, `~`, `:not`, `:is`, `:nth-child`, pseudo-elements, attribute operators, nesting.
- Properties: no shorthands (`border`, `background`, `flex`, `inset`), no per-side `margin-left`/`padding-left`/`border-top`, no `z-index`, `visibility`, `text-decoration`, `text-overflow`, `filter`, `outline`, `position: fixed|sticky`, `overflow-x/y`.
- Units: px and % only. No `em`, `rem`, `vw`, `vh`.
- At-rules: no `@font-face`, `@supports`, `@container`, `prefers-color-scheme`.
- One background model: a solid colour or a vertical two-stop gradient (`PaintStyle` in `crates/rf-core/src/style.rs`). One border width and colour for all sides.

What is there is done well: `var()`, `calc()`, grid, transitions, keyframes, good error messages.

SVG evidence: `crates/rf-svg/src/lib.rs`. Shapes, paths, groups, `use`, gradients. No `text`, `clipPath`, `mask`, `filter`, `<style>`. SVG is a picture behind `<svg src>`; its parts are not nodes, so CSS and animation cannot reach them. Paths are rasterized on the CPU into an atlas, so a large or zooming SVG costs CPU each time its scale changes.

Verdict: enough for icons and app chrome. Not enough to say "CSS and SVG support" to a web developer.

### 2.8 Porting from a web app: weak

- No HTML element names. Types are `box`, `text`, `input`, `image`. No `div`, `p`, `h1`, `button`, `a`, `ul`, `img`.
- Text must be in a `text` node. Bare text in a `box` works in the examples (`<box class="btn">Send</box>`), so there is some help, but inline flow exists only inside `text`.
- Default `display` is `flex` (row). In HTML it is `block`. Pasted layouts will be wrong without error.
- Border-box everywhere. This matches modern practice and is fine.
- Events: `crates/renderfi/src/input.rs` `bubble` finds the **nearest** handler and stops. No capture phase, no second listener on an ancestor, no `stopPropagation`, no `preventDefault`. Handlers are names, results are polled.
- No DOM-like API (query, classList and so on exist only in Rust as `find`, `select`, `add_class`).
- No JavaScript, by decision.

What carries over: the mental model (tree, classes, cascade, flex, grid, variables, transitions). What does not: almost any existing stylesheet or component, unchanged.

### 2.9 Remote control, inspect, debug: missing (profiler: strong)

Evidence: ROADMAP §4 lists the inspector and the UI test driver as planned. `rfSetDebugOverlay` outlines the hovered node. `crates/rf-trace` and `crates/rf-profiler` are done and write Chrome trace JSON.

The profiler is better than what Slint or egui ship. The inspector does not exist. See change 3.

### 2.10 The tree binds to any scripting language: OK base, gaps

Good:
- Handles are plain `u64` with generations. A garbage collector never has to free a node, and a stale handle is an error. This is the right choice.
- Values cross as one flat struct; atoms are interned once, so a property set is one call with no string lookups.
- `rfBeginTransaction`/`rfCommitTransaction` batch changes (thread-local in `crates/rf-capi/src/lib.rs` line 140).
- Re-entrancy has a rule: inside a widget callback, owner calls return `RF_ERROR_BUSY` and tree changes are queued (`submit`, line 316).
- Errors are codes plus `rfGetLastError` per thread. Easy to turn into exceptions.
- The Python helper keeps callbacks alive and stops exceptions at the boundary.

Gaps:
- **No node life-cycle signal.** A host that keeps a script object per node is not told when the node is destroyed (only native widget instances get `destroy`). There is no per-node user data slot. Hosts will leak or poll.
- **No tree reads** (2.2), so a script cannot walk what markup built. Markup gives back only the root handle.
- **No batch calls**: no "set N properties", no "create subtree from this array". Each property is one FFI call. Fine for C, slow for ctypes-style bindings (roughly 1 µs or more per call).
- **Returned strings live "until the next rfInput or rfUpdate"** (`RfAction.name`). A binding must copy at once. This is fine but must be a generator rule, not a habit.
- **No synchronous event hook.** Everything is an action after the fact, so a script cannot cancel a default action.
- `rf-gen` has no emitter for a script host yet (C, C++, Python only). The claim "a new binding is a new emitter" is only tested with ctypes, which is the easy case.

### 2.11 Native support (Rust, C, C++): strong in Rust, weak in C and C++

Rust: first-class. The widgets, dock, timeline, charts and terminal are all written on the public API.

C/C++: the native widget table (`RfNativeWidgetInfo`, spec line 416) is complete: measure, paint, event, cursor, props-changed, access, layout of children, text layout handles. That part is first-class. But a C or C++ **app** has no window, no renderer, no built-in widgets and no GPU target callback (DESIGN.md §4.0: "Rust-only for now"). So C/C++ is second to Rust today, not to markup.

### 2.12 Scripts create custom UX: OK for native widgets, missing for components

- A script-registered native widget gets the same hooks as a Rust one: layout, paint, input, focus, cursor, IME area, accessibility, typed reflected properties, use in markup. That is equal power, and `examples/python/widget.py` shows it.
- **Composite widgets are Rust only** (`rf_widgets::Composite`, `crates/rf-widgets/src/widgets/composite.rs`). A script cannot define "a control made of child nodes plus code" through the C API.
- **No markup components.** `docs/guide/markup.md` has `include` and `repeat`, but no `<template>`, no custom element with slots and parameters. This is the most HTML-like way to make reusable UI and it is missing.
- Popups, tooltips and focus hand-over live in `rf-widgets`, so a script widget cannot open a popup the way `select` does.

### 2.13 Thread safety: OK, honest and simple

What works off the owner thread: `Remote` + `Transaction` (create, set, append, insert, detach, destroy, set root), `DataSender`, image decoding, asset loading, reflection reads (`free` functions), tracing.

Contention points (`crates/rf-core/src/context.rs`, `Shared`):
- `queue: Mutex<Vec<Vec<Op>>>`: one lock per commit. Fine.
- `alloc: Mutex<HandleAllocator>`: one lock per created node from any thread. A worker that makes 100k nodes takes it 100k times. Reserve ids in blocks.
- `interner: RwLock`: read lock per string lookup; write lock for a new string.
- `registry: RwLock<Arc<Registry>>`: copy-on-write, cheap.

Limits:
- **No reads off the owner thread.** DESIGN.md §2.3 says a snapshot "later". A script on a worker cannot ask for a layout box or a property.
- "Thread-safe widgets" really means "widgets take changes from any thread through a queue". That is a good model, but say it this way.
- Queued changes fail late (`take_errors`). A script on a worker gets `RF_QUEUED`, not the real result.
- The worker must wake the loop itself (`platform.waker().wake()`). A C host has no waker because C has no platform.

For scripts on worker threads: workable for "compute, then post changes". Not workable for scripts that read the UI.

### 2.14 Game engine editor: weak today

What exists:
- Docking with tabs, splits, save and restore (`crates/rf-widgets/src/dock`).
- Render targets shown by `<image>`, filled by a callback with native handles (`rf_vulkan::TargetPass`), inside the UI frame's command buffer. Windows share one device (`VulkanRenderer::share_device`).
- A node graph native widget (`crates/rf-widgets/src/nodegraph.rs`, `apps/nodegraph`), a data grid, a tree view (90k rows in the bench), a property grid with schemas, a timeline, a terminal (console and logs can reuse it), undo in `rf-app-kit`.
- Several windows and popups (`apps/multiwindow`).

What is missing:
- **The engine cannot bring its own device.** `VulkanOptions` (`crates/rf-vulkan/src/lib.rs` line 79) has no fields for an external instance, device or queue. renderfi always creates them. Unity, Unreal and Godot style engines own the device. Same question for D3D12 and Metal.
- **No "draw the UI into my frame"** entry: no call that records the UI pass into a host command buffer and host image.
- **No external texture import with sync** (a host image plus layout, semaphore or fence). The target callback runs inside renderfi's command buffer on the UI thread, so the engine's render thread cannot fill it on its own schedule.
- **No pointer lock, relative mouse, cursor hide or confine** (no match in `crates` or `docs`). Fly cameras need them.
- **No gamepad** input.
- **No tear-off panels.** One `Ui` per window, and a node belongs to one `Context`. A panel cannot move to a new window without being built again. The dock has no floating window.
- **No virtualized grid of thumbnails** (the virtual `repeat` is one column with a fixed row height) and no thumbnail cache with a memory budget and cancel on scroll.
- **No vsync plan for several swapchains.** Each window presents in FIFO on the one UI thread. Two windows on a 60 Hz screen can block each other; an engine frame that shares the queue blocks too.
- Gizmos over a viewport: possible today with a `canvas` or native widget on top of the image, but pointer capture and the target's coordinate mapping are the app's work.
- D3D12 is "written, not yet run" and Metal is not tested on a Mac (README). An editor is mostly a Windows product.

## 3. Things that are good and should be protected

1. **The spec is the only source of the API.** Keep `rf-gen --check` in CI. Never hand-write a binding function.
2. **Generational handles and "errors, not crashes".** Keep every handle a number or a callback-scoped pointer.
3. **One writer, queued changes, atomic transactions.** Do not add locks around the tree. Add snapshots for readers instead.
4. **Change lists instead of tree walks** (`Tree::changed`). Any new pass must take its work from them. A pass that walks the tree "just once per frame" is the start of the end.
5. **Incremental equals full, checked bit for bit by random tests.** Every new cache needs the same kind of test.
6. **Zero work when idle.** Add a test that counts wake-ups and draws over ten idle seconds, with a caret, a tooltip timer and the accessibility bridge on.
7. **One GPU builder for all backends, thin backends, shared GPU tests.** Do not let a backend grow its own batching.
8. **fatmap as the reference**, with CPU and GPU pictures compared. This is what makes AI self-checks and CI goldens possible.
9. **"A feature you do not use costs nothing"** (the two shader variants, `Option<Box<NodeTransform>>`, one branch per hook). Keep measuring this.
10. **Widgets on the public API only.** It proves the API. Do not give `rf-widgets` private doors.
11. **Actions out, no app code called during layout or paint.** Keep this as the default even when a synchronous hook is added.
12. **No crates.** It keeps start time, size and audit cost low. The price is the text stack (change 8); pay it with OS libraries through `rf-syslib`, not by breaking the rule.
13. **Strict, located error messages for unsupported CSS.** Keep them when adding a compatibility layer.

## 4. Important changes, ranked by impact against cost

Cost: S = days, M = weeks, L = months.

### 1. Make the C API able to run a whole app (M)

What: put `rf-app`, `rf-platform` and the GPU renderers behind the spec. A small set: create a window for a context, run or step the loop, wake from any thread, clipboard, cursor, popups. Register the `rf-widgets` types in a C context (a flag in `RfContextCreateInfo` or a `pNext` struct). Offer one `rfRun`-style loop so that apps stop writing timers.

Why: without it, "bindings for any language" means "PNG files for any language". Scripting hosts, C++ apps and Python apps all need this. It also gives Rust users the simple loop.

If delayed: every script host invents its own window glue; the widget crates grow Rust-only habits (closures, traits) that are hard to expose later.

### 2. Complete tree reads and reflection in the C API (S)

What: `rfGetRoot`, parent, child count and child at index, type of node, find by id, `rfQuerySelector(All)`, hit test, list the set properties of a node, computed value of a property, node from an accessibility item. Add a per-node destroy notification (an action or a callback) and a user-data slot.

Why: inspectors, script hosts, AI drivers and test drivers all start here. `Ui::select`, `Ui::computed` and `Ui::find` already exist in Rust, so this is mostly spec lines.

If delayed: nothing can be built on the C API except write-only UIs.

### 3. One inspection and automation protocol (M)

What: a small server in a new crate, off by default, turned on by an environment variable or a call. JSON messages over a local socket (a Unix socket or named pipe first; TCP on localhost with a token for remote). It exposes what `rf-testkit` already does in process:

- tree: get document, query by css / role and name / text, describe node (type, set properties, computed style with rule origin, box, accessibility entry);
- act: pointer, key, text, wheel, focus, set property, set class;
- observe: wait for, actions log, warnings, tree-changed events, highlight node;
- capture: screenshot (PNG, through the CPU renderer or a GPU read-back), text dump, accessibility dump;
- profile: start, stop and fetch an `rf-trace` capture.

Do not implement the Chrome DevTools Protocol itself as the main protocol. Its DOM, CSS and Runtime domains assume a browser and JavaScript, and a half CDP confuses tools. Do copy its shapes and names where they fit (`DOM.querySelector`, `CSS.getComputedStyleForNode`, `Input.dispatchMouseEvent`, `Page.captureScreenshot`, `Accessibility.getFullAXTree`), because AI models and people know them. A CDP shim for Playwright can be a later layer on top.

Then build three clients on the one protocol: the devtools app (written in renderfi), a command line tool for AI agents (`rf-ctl query`, `click`, `snapshot`), and the test kit for other languages.

Why: this one piece answers goals 4, 5 and 9. The parts exist: locators, the accessibility tree, dumps, reflection, the debug overlay, the trace format.

If delayed: each tool grows its own access path into `Ui`; the inspector later has to unify them.

### 4. Harden the ABI before anyone depends on it (S)

What:
- Give every struct that the library reads or fills a way to grow: `sType`/`pNext`, or at least a leading `size`. First `RfInputEvent`, `RfAction`, `RfWidgetEvent`, `RfWidgetState`, `RfTextStyle`, `RfTextLine`.
- Add now, while it is free: timestamp, pointer id, pointer kind and pressure to `RfInputEvent`; a text direction and caret affinity to the text layout calls.
- Write the rule for unknown enum values (a binding must accept values it does not know).
- Add an ABI check to CI: sizes and offsets of all structs from the header compared with a stored file.
- Decide the string lifetime rule once and let `rf-gen` emit the copy in every binding.

Why: this is the stated product ("stable Vulkan-style C API"), and today most structs are not Vulkan-style.

If delayed: the first touch, pen or bidi feature forces a major version.

### 5. A frame clock, then an optional render thread (M)

What:
- Step 1: drive frames from the display (Wayland frame callbacks and presentation time, DXGI waitable swapchain, CVDisplayLink or CAMetalDisplayLink, Choreographer). Animation time is the predicted present time. Remove the 4 and 8 ms timers. Read input as late as possible before building the frame.
- Step 2: move "GPU builder + upload + submit + present" to a render thread. The display list is already plain data with `Arc`s, so the hand-over is cheap. The UI thread then never blocks in acquire or present, and several windows do not block each other.
- Keep step 2 optional so that the single-thread mode stays the simple default for embedded use.

Why: input latency, 120 to 240 Hz smoothness, several swapchains, and sharing a queue with an engine all depend on this.

If delayed: the timer loop gets copied into every app and binding (see change 1: do the loop once, with the frame clock inside).

### 6. Keep paint per node and add layers (M to L)

What:
- Keep a display-list chunk per node or per subtree boundary and build the frame's list from chunks with `Cmd::List`. The mechanism exists for native widgets already. Paint cost then follows the change, like style and layout do.
- Put the values that animate without a new picture (transform, opacity, scroll offset) into a small table that the list refers to. An animation frame then patches numbers and does not record or rebuild instances for untouched chunks.
- Add a real group layer: an offscreen target for group opacity, and later for blur, masks, blend modes and `backdrop-filter`. Decide now whether `z-index` and stacking contexts will exist; they change the paint order code.
- After that, damage rectangles come almost for free (changed chunks give them) and partial present can follow on the platforms that have it.

Why: this is the one place where the cost still follows tree size. It is also the base for the CSS effects on the roadmap.

If delayed: every new paint feature (per-side borders, outlines, filters) is written into the single big loop in `display_list` and must be moved later.

### 7. A web-compatibility layer for markup and CSS (M, in small steps)

What, in order of value per cost:
- CSS parser level (S each): shorthands (`border`, `margin-*`, `padding-*`, `flex`, `background`, `inset`, `overflow-x/y`, `gap` forms), units `em`, `rem`, `vw`, `vh`, `:not()`, `:nth-child()`, `+` and `~`, nesting, `prefers-color-scheme`.
- Engine level (M): per-side borders, `z-index`, `visibility`, `text-decoration`, `text-overflow: ellipsis`, `position: fixed` and `sticky`, general `linear-gradient`, several shadows, `outline`.
- An **HTML preset**: element names (`div`, `span`, `p`, `h1`-`h6`, `button`, `a`, `img`, `ul`, `li`, `label`, `section`...) as registered types with a small default stylesheet where `div` is `display: block`. Opt-in per document, so native-style apps keep `box` and flex defaults.
- Events: let an action carry the whole path, let more than one ancestor handle it, and add one optional synchronous filter callback on the owner thread for hosts that need "prevent default". Keep polling as the default.
- A porting guide and a lint tool that reads a web stylesheet and lists what will not work.

Why: goal 8, and it also makes AI output work more often, because models write web CSS by habit.

If delayed: nothing breaks, but each missing shorthand is a daily cost for every user and every AI run.

### 8. Decide the text stack before the text API is frozen (L)

What: put a shaper interface between `rf-text` layout and the fonts. Keep the built-in fast path for simple scripts. For complex scripts choose one:
- (a) OS shapers through `rf-syslib`: DirectWrite, CoreText, and HarfBuzz opened at run time on Linux and Android. Fits "no crates" and "static and dynamic linking of system libraries".
- (b) Write GSUB contextual lookups (types 5 and 6), GPOS, bidi (UAX #9), script itemization and line breaking (UAX #14) in `rf-text`. This is HarfBuzz-sized work.

Today (`crates/rf-text/src/gsub.rs`): single and ligature substitution only, plus `kern`. `docs/guide/css.md` line 377 lists the rest as unsupported. Note that many coding-font ligatures use contextual lookups, so even an editor for Latin text is touched.

Why now: `RfTextLine`, caret, hit test and selection rectangles in the C API assume one direction. Bidi changes what "the caret at byte offset n" means (two positions) and what a selection is (several rectangles per line: this one is already right).

If delayed: an ABI break for text, or no right-to-left support for the life of 1.x.

### 9. Open the GPU side to a host engine (L)

What:
- Create a renderer **from** a host device: instance, physical device, device, queue and queue lock for Vulkan; device and queue for D3D12; device for Metal.
- "Record the UI into this command buffer and this image" as a public call, so that an engine can composite the UI itself.
- Import a host texture as a target, with the sync rules written down (layouts, semaphores or fences, who waits for whom).
- All of it in the spec, with one pass struct per backend through `pNext`.
- With the platform work: pointer lock and relative motion, cursor hide and confine, gamepad events, and a tear-off path. For tear-off choose between "one context, several window roots" and "move a subtree between contexts". The first is cleaner and should be decided before more code assumes one root per `Ui`.

Why: goal 14. Without it renderfi can host a small built-in 3D view, but cannot be the UI of an existing engine.

If delayed: the renderer types keep assuming they own the device; the change gets wider with each backend.

### 10. Components in markup and composite widgets through the C API (M)

What: `<template name="card">` with parameters and slots, used as `<card title="...">`. Expose the composite life cycle (build parts once, sync, actions, popup, focus hand-over) through the spec so that a script can define a composite. Move popups and tooltips from `rf-widgets` state into something a script widget can ask for.

Why: goals 3, 8 and 12. Reuse by `include` and copy-paste does not scale.

If delayed: script hosts each invent a component model; they will not share widgets.

### Smaller items

| # | Change | Cost | Note |
|---|---|---|---|
| 11 | Selector invalidation sets and an ancestor filter | M | Today a class change restyles the whole subtree (`dirty::SUBTREE | SELECTORS`). Needed for 50k nodes with 2k rules. Measure first. |
| 12 | Measure and cut memory per node | S-M | Share `ComputedStyle` parts by `Arc`, box the grid fields, drop `NodeLayout` copies. Target under 400 bytes for a plain box. |
| 13 | UI Automation and NSAccessibility bridges; change events instead of a full tree build | M each | App Store and enterprise buyers ask for this early. |
| 14 | Markup hot reload that keeps nodes | S-M | Today the tree is replaced and ids go stale (`MarkupReplaced`). Match by id and key and patch. |
| 15 | Release profile: LTO, one codegen unit, `panic = "abort"` where allowed, strip | S | No `[profile.release]` exists. Likely 30 to 50% smaller binaries. Check that the C boundary still catches panics, or keep unwind for `rf-capi`. |
| 16 | Animation control API and finished events | S | Start, pause, seek, reverse; an action when a transition or animation ends. |
| 17 | Batch calls: set many properties, build a subtree from an array | S | Cuts FFI crossings for slow bindings. |
| 18 | Reserve node ids in blocks per thread | S | Removes the allocator mutex from hot worker loops. |
| 19 | Reads off the owner thread from a frame snapshot | M | Needed for scripts on workers and for the inspector not to stall the UI. |
| 20 | Fix the docs where they are ahead of the code | S | "Parallel inside a frame" (§2.3, app-loop.md), "every event and command is reflected" (§2.2), the two cold-start targets. |
| 21 | SVG: `clipPath`, `<style>`, `text`, inline `<svg>` in markup | M | Low priority; icons work. |
| 22 | Virtual grid for thumbnails with a decode budget | M | For asset browsers. |

## 5. Measurement gaps and a benchmark suite

What exists: `style_bench`, `tree_bench`, the vterm `bench`, `native_stress`, `app_kit_bench`, the timeline example. All compare renderfi with itself. ROADMAP §6 lists targets "to measure and keep in CI"; I found no CI job or stored results for them.

What is missing:
- Any number for a competitor.
- Cold start, memory, binary size and idle wake-ups as tracked numbers.
- Input latency end to end.
- Frame time **distribution** (99th percentile, missed frames), not best-of-four.
- Big-tree cases: 50k nodes on screen, 2k CSS rules.
- Numbers on Windows and macOS.

### Proposed suite: seven scenarios, each written once per toolkit

Toolkits: renderfi, Electron (current stable), Flutter desktop (release, Impeller where available), Qt Quick (release), Slint (release, its fastest renderer), egui (release, wgpu). Same window size (1600 x 1000), same scale factor, same fonts (bundle Noto Sans in each), same text and data files.

| # | Scenario | What it shows |
|---|---|---|
| A | Hello: one window, one button, one label | cold start, memory floor, binary size, idle |
| B | Editor shell: about 700 nodes (the modeler layout: menus, toolbar, tree, property panel, tabs) | start of a real app; hover, click and resize cost |
| C | List: 100k rows of icon + two texts, virtualized; scroll at fixed speed for 10 s | scroll frame times, memory with big data |
| D | Dense grid: 10k visible cells that all change text every frame | worst-case text and paint throughput |
| E | Animation: 500 cards, each with a transform and opacity transition, running for 10 s | compositor path, frame pacing at 60, 120, 240 Hz |
| F | Typing: a 10k-line text field, 600 key presses at 20 per second | cost per key, latency |
| G | Theme switch and window resize sweep on scenario B | whole-tree restyle and relayout |

### Numbers to record

- **Cold start**: process start to first presented frame. Use the compositor's presentation time or, on any OS, a 240 or 1000 fps camera or a photodiode. Run 20 times after a reboot-like cache drop (`echo 3 > drop_caches` on Linux) and 20 times warm. Report median and 95th percentile.
- **Memory**: for Electron and anything with several processes, sum over all processes. Report PSS on Linux (`smem` or `/proc/*/smaps_rollup`), private working set on Windows, footprint on macOS. Measure after first frame and after the scenario.
- **Binary and install size**: the full folder a user must download, compressed and unpacked.
- **Idle**: 60 s untouched. CPU time used (`/proc/pid/stat`), wake-ups per second (`perf stat -e sched:sched_wakeup` or `powertop`), GPU frames presented (must be 0), package power where RAPL is readable.
- **Frame time**: present-to-present intervals from the OS, not from the toolkit: Wayland presentation feedback or `MangoHud` logs on Linux, PresentMon on Windows, Instruments on macOS. Report median, 99th percentile, worst, and frames missed.
- **CPU and GPU work per frame**: main thread CPU time per frame (`perf` or the toolkit's own tracer as a cross-check), GPU time from timestamp queries where possible.
- **Input latency**: hardware click to pixel change. A cheap rig: a microcontroller that acts as a USB mouse and reads a photodiode on the screen. Without hardware: Typometer-style screen capture for typing (scenario F). Report median and 95th percentile at 60 and at 144 Hz.

### Rules for fairness

- Release builds with each vendor's recommended flags; write the flags down.
- Vsync on for pacing tests; a second run with vsync off (or offscreen) for throughput tests, stated as such.
- Same machine, same compositor, same power mode; one integrated GPU laptop and one desktop with a discrete GPU.
- Each scenario app is written in the toolkit's normal style (Flutter `ListView.builder`, Qt `ListView` with delegates, a virtualized React list in Electron). Ask someone who knows the toolkit to review it, and publish the sources.
- Warm up 2 s before measuring. Run each test at least 5 times and report the spread.
- Publish the losses too. A suite that only shows wins will not be believed.

### In CI for renderfi itself

- Headless per-commit numbers for scenarios B to G on fatmap and on lavapipe: UI CPU time per step, allocations per frame, node memory. Fail on a 10% step.
- A nightly run on real hardware for start, idle and frame times.
- The idle test from section 3 as a normal test.

## 6. Open questions I could not settle by reading

- Real frame pacing on Wayland: the swapchain is FIFO and the loop uses timers; whether frames are missed in practice needs a run.
- Whether atlas rasterization for many new glyphs or large paths causes long frames (it runs on the owner thread).
- D3D12 and Metal are untested on their systems, so everything said about them is about design only.
- Actual memory per node. My number is an estimate from struct fields.
- Other agents are working in worktrees under `.claude/worktrees`; master may gain some of the "in progress" roadmap items soon. This review is of master as it was.
