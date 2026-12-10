# renderfi roadmap and backlog

The goal: rich desktop and mobile apps (an Electron replacement) that start
faster, use less memory and draw faster than a browser engine, written in
markup + CSS + native code, with bindings for any language.

Status legend: **done**, **in progress** (an agent or branch is on it),
**planned** (next), **later**, **held** (on hold by decision:
Android, more script hosts, an SSH client in the browser, the modeler's
Materials tab).

## 1. Platforms and GPU backends

| Item | Status |
|---|---|
| Linux: Wayland, X11, headless; Vulkan; CPU (fatmap) | done. Since 2026-11-30 the CPU renderer is the opt-in feature `cpu-renderer` on every target: a default build has only the GPU renderers (DESIGN.md §10) |
| Windows: Win32 platform layer, D3D12 backend | done; runs on the user's PC (modeler, multiwindow, vterm on ConPTY). Open: the CPU renderer is slower than on Linux (docs/platforms/windows.md, "CPU renderer: open work") |
| macOS: AppKit platform layer, Metal backend | done; runs on the user's Mac (modeler, multiwindow, Swift demo) |
| The web: WebAssembly (`wasm32-unknown-unknown`, no crates), a canvas as the window (`rf-platform` web backend), WebGPU (`rf-webgpu`, WGSL shaders), `fetch` for assets, `rf_app::run` for apps that cannot own a loop, a hand-written loader (`web/renderfi.js`) | done without a browser: the hello app, the showcase and the game HUD build, start and draw with a real WebGPU (Deno) in `scripts/test_web.sh`, and the hello app's pictures match rf-vulkan's. File open, drops of files and downloads are tested in a headless Chromium with the modeler (`scripts/test_web_browser.sh`). Autofill of whole forms (2026-12-04): a hidden `<form>` with an `<input>` per field, so browsers fill logins in and offer to save them; tested in a headless Chromium, the browser's own list and "Save password?" not yet tried by hand. 3D scenes draw with the same pixels as rf-vulkan's (`examples/web_3d`). Emoji and scripts the app's fonts lack are drawn by the browser (a cluster fallback, 2026-11-30). Open: mipmaps of render targets, LCD text, threads (decoding off the page's thread), the developer tools, the C API, popups as layers of the page |
| The website www.renderfi.com: the landing page and the live demos (`site/`, `site/apps.txt`: the showcase, effects, a product viewer, the game HUD, hello and the modeler), built by `scripts/build_pages.sh` in the workflow `web-demos.yml` on each push to `master` and put on GitHub Pages | done (2026-11-30) |
| The modeler on the web: File > Open and drops of files load glTF in the browser, Save downloads the scene | done (2026-11-30) |
| iOS: UIKit platform layer on the Metal backend: `rf_platform::launch` (the scene life cycle, the app's own loop), touch and pen, hardware keys, the keyboard on the screen with the field's hints (`inputmode`, `enterkeyhint`, autofill), `env(keyboard-inset-*)`, safe area, display link, appearance, life cycle, clipboard, haptics, Core Text for emoji, rf-services (document picker, Documents, URLs, notifications), rf-audio (RemoteIO); `scripts/build_ios.sh` (bundle, signing, simulator and device) | done (2026-12-02): drawing and touch run on an iPhone and in the simulator; the keyboard hints, haptics, services, clipboard, hardware keys, background and audio compiled and tested headless, not yet seen on a device (docs/platforms/ios.md). Autofill of whole forms (gap 600, 2026-12-03): a hidden `UITextField` per field of the form, saved logins, codes, "Save password?"; the steps tested headless, the UIKit calls type-checked, not yet seen on a device. Keyboard avoidance (2026-12-04): the focused field scrolls above the keyboard with the keyboard's own slide, tested headless. Open: `UITextInput` on the view itself (marked text and the system's editing in fields without `autocomplete`), key repeat, VoiceOver, drag and drop |
| Android: NativeActivity with a small Java activity (no Gradle) and hand-written JNI (`rf-jni`): the app's own `main` on a thread, touch and pen, pinch on `on-pinch` nodes, hardware keys, the keyboard on the screen with the field's hints, `env(keyboard-inset-*)`, safe area, immersive mode (`WindowDesc::fullscreen`), choreographer frames, dark mode, life cycle with a new surface after the background, turning the device, clipboard, haptics; Vulkan; `scripts/build_android.sh` (APK, emulator and device), `scripts/check_android.sh` | done (2026-12-03): runs on a phone and in the emulator (docs/platforms/android.md). Keyboard avoidance (2026-12-04), tested headless. Open: TalkBack, permissions at run time |
| Static and dynamic linking of every system library (`rf-syslib`) | done |
| OS drag and drop, multiple windows, popup windows, clipboard formats | done |
| System appearance (dark/light, accent, reduced motion, high contrast) | done |
| File open/save dialogs (xdg-desktop-portal, IFileDialog, NSOpenPanel): `rf-services` | done on Linux; Windows and macOS type-checked |
| Notifications (`rf-services`) | done on Linux; Windows balloons and macOS type-checked; Windows toasts later |
| Tray / status icon, badges | planned |
| Single instance, deep links / URL schemes, file associations, open URLs (`rf-services`) | done on Linux; Windows and macOS type-checked; macOS `openURLs:` needs the AppKit platform layer |
| Printing (portal, Win32 print, NSPrintOperation) | later |
| Power, battery, network state, idle/lock events | later |
| Screen-reader bridges: AT-SPI (Linux) | done |
| Pointer lock with relative motion (`set_pointer_lock`, `PointerDelta`, `PointerLockChanged`): Wayland, X11, Windows, macOS, headless | done on Linux; Windows and macOS type-checked |
| Pinch events (`Event::Pinch`) on Linux: Wayland pointer gestures, X11 XInput2 gestures (macOS sends them) | planned (open gap) |
| Number pad keys without NumLock: the modeler's number pad views (1, 3, 5, 7, `.`) need NumLock on | planned (open gap) |
| Screen-reader bridges: UI Automation (Windows), NSAccessibility (macOS), a DOM copy with ARIA (web); live regions (toasts) on all | written: Linux and the web tested without a person, Windows and macOS type-checked with their logic unit-tested; not yet tried with Narrator, NVDA or VoiceOver (docs/screen-reader-tests.md) |

## 2. Rendering and text

| Item | Status |
|---|---|
| Crisp text: hinting, gamma, LCD subpixel, `font-smooth`, `text-rendering` | done |
| Colour emoji, grapheme clusters, system font index and fallback | done |
| Right-to-left and bidirectional text (UAX #9), Arabic/Hebrew shaping, `direction` and `dir="rtl"` mirroring | done (DESIGN.md §5.4). Later: Arabic fonts that need multiple and contextual substitution (the newer Noto Sans Arabic, Naskh, Kufi), Nastaliq, visual caret movement |
| Math typesetting (`rf-math`): MathML Core and a TeX subset, OpenType MATH layout, inline and display, in Markdown | done |
| An equation editor (`<math editable>`): a structural caret, templates by typing, commands for a toolbar, undo, TeX and MathML on the clipboard, C API | done. Later: a caret inside `mtext`, `mmultiscripts` and `aligned` rows by hand |
| Complex shaping for Indic scripts (GSUB/GPOS beyond Latin) | later |
| Variable fonts (fvar/gvar), font features in CSS (`font-feature-settings`, `font-variation-settings`, the `font-variant` longhands, `font-synthesis`, `font-optical-sizing`) | done (css.md, Variable fonts) |
| Effect layers: correct group opacity, CSS `filter`, `backdrop-filter` (glass, kept while nothing behind it changes), masks, blend modes | done (css.md, Effects), with every blend mode of CSS and `background-blend-mode` (2026-11-30). Later: a kept backdrop inside a layer or a 3D transform |
| The glass material (Apple's Liquid Glass): `material: liquid-glass` and the `glass-` properties of renderfi, computed on the GPU from the node's rounded box (a curved rim that refracts by Snell's law with four profiles, dispersion, a tint that adapts, a key light with a specular and a Fresnel rim that reflects the blurred backdrop, a shade); glass groups that flow together (`glass-merge`); the skin Liquid Glass (Harbor with glass) uses it | done (css.md, Liquid glass; perf-log.md, The glass material) (2026-12-04; the lens and the lights 2026-12-05). Later: a glass shaped by `clip-path`; the rim inside a 3D transform with perspective on the CPU renderer; the pictures on the other GPU backends on real machines (their shaders are made by rf-shadergen and compile) |
| CSS 3D transforms: `perspective`, `rotateX/Y`, `translateZ`, `matrix3d`; plus `matrix` and skew | done |
| Transparent windows and OS materials (Mica/Acrylic, macOS vibrancy, Wayland/KDE blur), also in the C API | done on Linux; Windows and macOS are written and compile, not yet run on a real machine |
| Styled boxes: `clip-path`, a border per side (solid, dashed, dotted), a radius per corner, `outline`, gradients and pictures as `background-image` in layers, several and inset box shadows, `text-shadow`, `font-weight` 100 to 900, the `border`, `outline` and `background` shorthands; all of it blends in transitions and keyframes; the effects gallery (`cargo run -p effects`) | done; `conic-gradient`, `border-image` and `mask-border`, and the `wght` axis came on 2026-11-30. Later: dashes that follow round corners, more than two text shadows |
| Incremental layout and style reuse | done, with selector invalidation sets, an ancestor filter and shared styles (DESIGN.md §2.5.2) |
| Web compatibility of CSS and markup (review item 7): units (`em`, `rem`, `vw`, `vh`, `vmin`, `vmax`, `ch`, `ex`), `calc()` with all units, `min()`/`max()`/`clamp()`, all color names, `hsl()`, `hwb()`, `color-mix()` (srgb, srgb-linear, oklab, oklch, hsl, hwb), `currentColor`; shorthands split at parse time; selectors (`+`, `~`, `:not`, `:is`, `:where`, `:has`, `:nth-*`, attribute operators, `:focus-within`, `::before`/`::after`); `position: fixed` and `sticky`, `z-index` with stacking contexts, `visibility`, `overflow: auto` and `clip`, `order`, baseline alignment, `wrap-reverse`, `aspect-ratio`, `box-sizing`, content sizes (also in `min-*`/`max-*`), `transition-*`, `animation-*` and single grid-line longhands, multi-column with text that breaks across columns and `break-inside`; `display: contents`; `text-decoration`, `text-overflow`, `text-transform`, `white-space` forms, `word-break`, `overflow-wrap`, `text-indent`, `vertical-align`, `tabular-nums` (the font's `tnum`), dotted, dashed and wavy decorations, `user-select` (selecting plain text with the mouse); all `cursor` keywords, `@supports`, `@layer`, `@container`, `@property` (typed and animatable), `inherit`/`initial`/`unset`/`revert`; the HTML preset (HTML element names with a browser-like user-agent sheet; tables on one Grid with `colspan` and `rowspan`; checkbox, radio, range and `select` as rf-widgets controls) | done (DESIGN.md §2.6.1, guide: css.md and porting-from-the-web.md). No table layout and no floats, by decision. What is left is in docs/parity.md (the rows that are `partial` or `missing`) |
| CSS waves A to D: the cascade 5 order, `revert-layer`, `all`, counters and `@counter-style`, colors (`lab()`, `lch()`, `color()`, relative colors, `light-dark()`, math in channels), math functions, `dvh` and `lh`, `env()`, style queries; subgrid; `display: contents` without a box, `flow-root`, `list-item` and `::marker`; column breaks and boxes that flow across columns; writing modes and the logical properties; inline boxes with backgrounds and borders, `box-decoration-break`; overflow per axis, `field-sizing`, `calc-size()`; anchor positioning; `clip-path` shapes, masks, `border-image`, blend modes, `image-set()`, `cross-fade()`; scroll-driven animations, `animation-composition`, motion paths; SVG paint by CSS; `::-webkit-scrollbar`; generated content (`quotes`, images in `content`); `@import` with layers and conditions, `@custom-media`, `@scope` limits, `:open`, `:state()`; `attr()` with types, `sibling-index()`, `if()`, `progress()`, `contrast-color()`; `::first-line` and `::first-letter` | done (guide: css.md; the counts are in docs/parity.md). Not planned for now, each with a way around in parity.md: masonry, Indic shaping in the core, upright CJK in vertical text, SVG filters on nodes |
| `matchMedia` in code and media signals (`ui.match_media`, `ui.set_media_signal`, `rfMatchMedia`, `window.matchMedia` in the QuickJS host) | done (2026-11-30, guide: css.md) |
| Scroll physics: kinetic scrolling, overscroll, scroll snapping, smooth scroll | done (X11 smooth scrolling through XInput2, and gliding inside native widgets: later) |
| Scroll bars the pointer can use, one implementation for scroll containers and native widgets (`renderfi::scrollbar`): drag the thumb, page on the track with repeat, Shift+click or the system setting jumps (macOS "Jump to the spot", `RF_SCROLLBAR_JUMP`), wider under the pointer with hover and held colors (`--rf-scrollbar-hover-size`, `-hover-color`, `-active-color`, `-track-color`), the bar takes the pointer before the content, `scrollbar` role with a value screen readers set; the data grid and the code editor (whose overview marks jump) use it | done (guide: scrolling.md, skinning.md). Later: a range and a set-value event for parts of native widgets written in C (their bars cannot be told to screen readers yet); the GTK setting "primary button warps slider" on Linux; scroll bar parts as nodes for `::part()` rules |
| Video playback (`rf-video`, optional): the `video` element as a player on the UI clock (seek, rate, loop, the events as actions, `object-fit`, no work while paused or out of sight), decoders as providers, a built-in decoder (AVI with RGB or Motion JPEG frames) for every platform, GStreamer on Linux opened at run time | phase 1 done (guide: video.md; DESIGN.md 2.13). Phase 2: sound through rf-audio, Media Foundation, AVFoundation, the browser's video element on the web, controls, YUV frames straight to a texture, `rfEnableVideo` for the bindings |
| Audio (`rf-audio`, optional): devices (PipeWire, ALSA, WASAPI shared and exclusive, CoreAudio on macOS and iOS, AAudio on Android, Web Audio with an AudioWorklet, a null host with a test clock), change events, latency; a real-time mixer graph (tracks, buses, sends, master, pan laws, mute and solo, sample-accurate automation and smoothing, graphs compiled off the audio thread and swapped whole, lock-free queues, no allocation on the audio thread, checked by a test); AVX2/SSE2/NEON kernels; peak, RMS and LUFS meters; a varispeed clip player with voices (every start plays; a voice limit that steals the oldest or skips, counted in EngineStats) and `Mixer::instant_of` to time a haptic with a sound; a test tone; WAV and FLAC decoders; `examples/mixer` with 16 tracks; a benchmark (docs/audio.md) | done on the null host; PipeWire, ALSA, WASAPI, CoreAudio and AAudio type-checked (CoreAudio on iOS also linked for the simulator, AAudio linked into an APK), not yet run on devices; Web Audio plays in a headless Chromium test. Next: MIDI, transport, inserts and CLAP hosting, Ogg/Opus/MP3, recording (docs/audio.md) |
| PDF viewing (render pages to images) | later |
| Many pictures without a special widget (the image cache): `image` nodes of asset files decode at their size on screen (JPEG at 1/2, 1/4 or 1/8 in the inverse DCT, other formats scaled down after with an area filter); on screen first, then near the view, then the rest while the cache is less than half full; decodes of rows that scroll away go back, those of removed nodes are cancelled; decoded pixels within a byte budget, off screen longest dropped first, leaving a blurred 8-pixel preview; `:loading` and `:broken`; `image_stats` counters (and `rfGetImageStats`); on the web, decodes in time slices of `update`; picture pages of the GPU atlas reused least recently drawn first; a JPEG encoder in rf-image; `examples/thumbnails` (10,000 photos made at run time) with a bench | done (guide: assets.md, "Many pictures"). Later: the EXIF thumbnail of a JPEG as its first preview, a dominant colour before the first decode, decoding on web workers, CSS `background-image: url()` from asset files through the cache |
| 3D draw styles in `Scene3d` (shades, lines, points, cull, depth, bias, outline) on the CPU, Vulkan, D3D12, Metal and WebGPU | done (D3D12 and Metal type-checked; WebGPU tested with Deno) |
| `Camera::project`, `unproject`, `ray`, `world_per_pixel`; `Anchor3d` (a UI node at a 3D point) | done |
| One-sample scenes (`Scene3d::samples`) and reading target pixels back without waiting (`request_target_pixels`, `take_target_pixels`) | done on Vulkan |
| Base color textures in `Scene3d` (`draw_textured`), with wrap modes and nearest reading (`Texture3d::wrap`, `nearest`) | done on the CPU and Vulkan; D3D12 and Metal written and type-checked, not run yet |
| glTF metallic-roughness materials lit per pixel (`Material3d`, `draw_material`): base, metallic-roughness, normal, occlusion and emissive maps, alpha mask and blend, double sided | done on the CPU and Vulkan; D3D12 and Metal written and type-checked (the pixel shader comes from rf-shadergen; its HLSL passes the Vulkan tests), not run yet; WebGPU draws them with the same pixels as Vulkan (Deno's WebGPU in `scripts/test_web.sh`) |
| Target pixel readback on D3D12 and Metal | planned (open gap: nobody could run the code) |

## 3. Widgets and app framework

| Item | Status |
|---|---|
| Widget pack 1, docking, tree-view, timeline, native widgets | done |
| Markup components: `<component>` with typed props, `{prop}` bindings, slots, scoped style (`:host`, `::part`), actions, files, URLs, hot reload, C API | done (DESIGN.md §2.8.1, guide: components.md). Later: `<repeat>` and `<include>` inside templates, widget skins as components |
| Skins: every widget is styled with CSS only (parts with `::part()` names, the `icon` property, metrics and timings from CSS, cached skin variables for the data grid, node graph and code editor, `:focus-visible`, skinnable scroll bars); built-in skins Harbor (macOS-inspired), Mono (flat) and Slate (Windows-11-inspired) with dark and light sides, `Widgets::use_platform_skin`, part templates from components, the gallery `apps/skins`, a contrast test of every text in every skin and state (`rf_testkit::low_contrast`) | done (DESIGN.md §2.8.2, guide: skinning.md). Later: the skins use multi-stop gradients, inset and multiple shadows, per-side borders and `backdrop-filter` when the paint model has them; props for part templates |
| Widget registration gaps: child layout, composite trait, C text layout, nested lists, Python widget | done |
| Tree-view row templates and columns | done (with expand and collapse slides) |
| Tree-view: opening and closing slide (only the rows on screen move; `--rf-tree-expand-time`, reduced motion) | done |
| Tree-view overhaul: slides that always run (keys, clicks, `*`, the app's model changes, under a filter, after a scroll) and add up when they overlap; the scroll height follows a closing gap; a row template per item kind (`<tree-template kind>`), a loading row and lazy children (`on-load`, `set_tree_loader`), indentation guides, filter marks (`tree-match`), `on-expand` and `on-activate`, Enter and `*` keys, `tree_expand`, `tree_reveal` opens parents, natural sort; the C API (`rfTree*`); a randomized picture test against a new UI | done (guide: widgets.md#tree-view). Later: drag and drop between two trees and to other widgets, async children with a page size (very wide folders), cell editing by keyboard in tree tables, a hover that follows rows sliding under a still pointer (the engine updates hover only on pointer events) |
| Property grid and data grid | done (data grid with template columns: widgets and components in cells) |
| Data grid template columns: widgets, components or markup in the cells in view, pooled and reused while scrolling, changes back to the source (undoable), keys into cells and back, sorting and copying by value, cells inside their gridcells for screen readers, rows of their own heights, `rfDataGridSetColumnTemplate` | done (DESIGN.md §2.8.3, guide: data-grid.md). Later: measured auto row heights, a grid source from C |
| Widget pack 2a: toolbar, tabs, accordion, radio, segmented, progress, spinner, breadcrumbs, search/password fields | done |
| Widget pack 2b: dialogs, focus scopes, toasts, combo box, date/time pickers | done |
| Undo/redo, form validation, locale number/date formatting | done |
| Assets: bundles, includes, hot reload, async network loading | done |
| Network layer for ported web apps (`rf-net`, optional): fetch-style HTTP (all methods, bodies, streaming download and upload with progress, timeouts, cancel, redirects, compressed bodies, a cookie jar per client, auth), kept connections with HTTP/2 and an HTTP cache shared with the asset loader (`rf_http::stack`, `rf_http::cache`), WebSockets, Server-Sent Events, a small `localStorage`; futures with a UI executor (no runtime); OS stacks: libcurl (Linux), WinHTTP, NSURLSession, Java through JNI (Android), the browser; a mock transport; C API (`rfFetch`, `rfSocketOpen`, `rfStorage*`, feature `net`); `examples/net_demo` | done on Linux (tested against a local server); WinHTTP and NSURLSession type-checked; Android type-checked and built into an APK, not run; the web type-checked, not run (guide: networking.md). Later: saving the cookie jar, HTTP/3, a reactive store (`rf-store`) |
| Async work and routes: cancel tokens (`AbortController`, `AbortSignal.timeout`, `any`) for rf-http and rf-net, promises and `spawn_blocking`, `Ui::scope(node)` (work that stops when its node goes), `UiExecutor::spawn_in`; cancel groups in the C API and awaitable `rfFetch` in Python, C++ and Swift (`async=callback`); `rf-router` (optional): a route table in markup with nested routes, outlets, index, redirects, not found and lazy pages, params and the query as data paths, `<nav-link>`, back and forward from keys and mouse buttons, scroll and focus per entry, deep links, the browser History API on the web, `rfNavigate` and `rfGetRoute`; the showcase demo `app/router` | done (guides: async.md, navigation.md). Later: route loaders, blockers, native back gestures, a base path on the web, view transitions |
| Server data like React Query (`rf-query`, optional crate): a shared cache with query keys and prefix filters, stale and gc times, refetch on mount, focus (`env.focused`), reconnect (`env.online`) and interval, retries with backoff, one fetch per key, `enabled`, `select`, placeholders and `keepPreviousData`, mutations with `onMutate`, rollback, `onSuccess` and `onSettled`, `invalidateQueries`, `setQueryData`, `cancelQueries`, infinite queries, a persisted cache with `maxAge` and `buster` (rf-net's `Storage`); results as signals; the times on the UI clock; `settle` for headless tests | done (guide: howto-query.md). Later: Suspense, callbacks per `mutate` call, a C API and the bindings, a cache shared between windows |
| Security review of the loading paths (docs/security.md): fixes with tests for nesting, selectors, redirects, include chains, image bombs, SVG, the LSP workspace file | done |
| Sandbox for documents that are not trusted: `Ui::load_document` with a `DocumentPolicy` (contained drawing, element and action lists, origin policy, limits while parsing and decoding, scoped style, data paths), signed bundles (Ed25519), C API, fuzz test, `examples/remote_ui` | done |
| Sandbox, later: a time budget per document, frame limits for animations of the app's own loads, limits for fonts when documents can load them, the decoder cases listed in docs/security.md "What is left" | planned |
| Rich text editing in place: `contenteditable` and `plaintext-only` on any node, a model of blocks (paragraphs, headings, quotes, nested lists) with styled text made into real nodes, an edit changes only the nodes of its blocks, commands (`Ui::text_edit`, `rfTextEdit`), the state for toolbars (`text_format`), beforeinput that can cancel, input and selectionchange, the Selection API (anchor and focus, set, extend, collapse), undo, rich clipboard as markup, drag and drop, the input method, `markup={bind path}`, `:placeholder-shown`, a textbox for screen readers, a showcase demo | done (guide: rich-text.md). Later: images and other nodes inside the content (embeds), `dir` per block, Range objects |
| The showcase app (`apps/showcase`): every CSS animation, transition and effect as a live demo with its CSS and markup in code editors that apply as you type (parse problems inline), Replay, Reset, a speed slider (the UI clock, 0.1x to 2x), a stress switch (50 to 500 copies), reduced motion, frame rate line and profiler, skins; demos for the effects work wait behind a card until this build has their CSS; headless tests of every demo with golden frames | done (guide: showcase.md). Later: the effects demos light up as the effects work lands |
| Native widgets can transform and fade the children they place (`Children::place_with`); `<carousel>` widget and a custom-carousel guide example | done |
| Code editor (syntax highlighting, gutters, folding, multi-cursor, minimap, find, editor services): `rf_widgets::code`, `rf-syntax` | done |
| Copy, cut and paste with no app code: one key table for every editable widget (`renderfi::EditKeys`: Cmd on macOS; Ctrl, Ctrl+Insert, Shift+Insert, Shift+Delete and Super on Windows and Linux, Omarchy's Super+C/V/X), clipboard requests of the UI that `rf_app::ClipboardHost` serves in `AppWindow`, the tools' own windows and the C API's run loop (`rfSetClipboardKeys` to opt out), rich text as HTML, multi-caret copy and paste in the code editor, the data grid, the primary selection and middle click paste on Linux, the edit menu on a right click (rf-widgets, language keys) | done (guide: app-loop.md#clipboard). C native widgets get the edit commands as `RF_WIDGET_EVENT_COMMAND` and copy through `RfNativeWidgetSelectInfo`. Later: a C widget whose text is selected by ranges (`Selectable::Text` is Rust only); Paste disabled when the clipboard is empty |
| Language servers for the code editor (LSP client: diagnostics, completion, hover, signatures, definitions, references, semantic tokens, inlay hints, format, rename, code actions; restarts after crashes; C API): `rf-lsp`, the `code` app opens a folder | done (drawing inlay hints and snippet placeholders later) |
| Markdown viewer | done (`rf-markdown`, with math and the shared highlighter) |
| Charts (line, bar, area, scatter, pie on canvas; large data downsampling) | done (`rf-charts`) |
| Local data store (`rf-store`, optional crate): typed collections, unique and compound indexes, queries (filter, text match, sort, offset, limit), live queries that change by what changed with exact row diffs, transactions from any thread applied once per frame, undoable change sets, views for `<repeat>`, the data grid, the tree view and charts that touch only changed rows, persistence (append log with snapshots and crash recovery, SQLite through the system library, IndexedDB on the web), C API (`rfCreateStore`...), `examples/store_sync` (outbox, optimistic writes, rollback, offline, refresh), a 100k bench | done (guide: data-store.md). Later: a full-text index for text match on big collections, queries over several collections (joins), schema migrations with code, the IndexedDB backend tried in a real browser, a C API for change sets and undo |
| Spell checking (Hunspell via syslib, Windows spell checker, NSSpellChecker) | later |
| The device's tilt: CSS `env(device-tilt-x)` and `env(device-tilt-y)` from the motion sensor (iOS Core Motion, Android the game rotation vector, the web `deviceorientation` with Safari's permission at a tap), smoothed, at most 30 values a second, only the reading nodes styled again; the sensor runs only while a style reads it; 0 with reduced motion | done (css.md, The device's tilt) (2026-12-05): tested headless with the pretend sensor of the headless platform; the sensors type-checked, not yet seen on a device. Next: the Liquid Glass skin turns its light with it |
| Touch screens: fingers and pens with their kind and id (`Input::Pointer`); a drag scrolls and flings, tap, long press (the context menu), two-finger pinch and pan, `:hover` that does not stick, the on-screen keyboard on the web | done (guide: markup.md#touch-and-pens). Every finger on Windows (`WM_POINTER`), Wayland (`wl_touch`) and X11 (XInput 2.2). Later: pens on Linux (the tablet protocol), pressure and tilt for pens, a finger drag for native widgets that scroll themselves, drag and drop that starts with a long press |
| The modeler (`apps/modeler`) as a working 3D modeler in app code: mesh crate, `<viewport-3d>` widget, shading modes, picking (CPU, and hover on the GPU), gizmo, edit tools, OBJ and glTF import, keyframes, undo by snapshot; guide page `custom-widgets-modeler.md` | done |
| Modeler: glTF export | done (`apps/modeler/crates/mesh/src/gltf_export.rs`) |
| Modeler: a cleaner Materials tab (dividers, grouped sections, less clutter) | held (low priority) |
| The terminal as a widget (`rf-terminal`): `<terminal command>` runs a program on a pty (ConPTY on Windows); without `command` the app carries the bytes (`rf_terminal::write`, `term.input` actions) for SSH, serial ports and the like; colors by `--rf-term-*` variables; `rfEnableTerminal` and the `rfTerminal` functions in every binding; `apps/vterm` is a thin app around it; `examples/terminal`, `examples/python/terminal.py`, and `examples/ssh-client` (a Cargo project of its own with crates.io dependencies, outside the workspace) | done (2026-11-30, guide: terminal.md) |
| An SSH client in the browser (it needs a WebSocket API for apps and a relay) | held |

## 4. Tools

| Item | Status |
|---|---|
| Profiler (rf-trace, rf-profiler, GPU lane) | done |
| Modes: release, debug, editor (`Ui::mode`, `RF_MODE`, `@media (renderfi-mode)`, `debug-only`, `editor-only`, C API) | done |
| Source positions in markup and CSS (file, line, byte spans; debug and editor mode only) | done |
| Inspection and automation protocol (`rf-inspect`: JSON over a local socket, CDP-like names, events) and the `rf-inspect` command-line tool | done; the profiler stream over the protocol (`Profiler.enable`, `Profiler.data`, `rf-inspect profile`): done |
| Real-time inspector (pick, elements, styles with live edits and a CSS diff, computed, box model, flex/grid overlay, accessibility, reflection; over the window, docked, own window) | done |
| Shared tool host for the profiler and the inspector (`rf-tool`; one placement state machine, `rf_tool::Placement`) | done |
| Developer tools as add-ins (`rf_app::AddIn`, `rf_app::tools::install`, `rfInstallTools`, `RF_TOOLS=1`): no line in the app's loop; `FrameClock`, `Renderer::draw`, `Ui::input`, `AppWindow`, `run` and the C run loop call them | done (guide: inspecting.md) |
| Layout editor at run time (`rf-editor`, Ctrl+Shift+E, `rf_app::tools::set_editing`): selection and handles (size, padding, margin, gap), drag and drop in the app and in the element tree, a palette from reflection, typed attribute fields, classes and "extract to class", write-back into `.rfml` and `.css` (only the changed bytes), a diff, save and export, undo and redo, save as component, every operation a protocol method and an `rf-inspect edit` command | done (DESIGN.md §8.2, guide: editing-layouts.md). Later: handles on the left and top edges, grid track handles that write `grid-template-*`, editing a component's template through its instances, a `<style>` block for new rules when the app has no CSS file, rulers and snapping |
| Translations at run time: an edit of a text with a language key changes the key in the language on show, for every node with the key (`Ui::set_translation`, only those nodes laid out again); the inspector's Props note and "edit only this node", placeholders marked and checked, a Lang tab with every language side by side, missing keys, a key search and a language switch; the layout editor writes `.lang` files (only the value's bytes, new keys beside their kind) with diff, save, undo and export; many languages per UI with their files and hot reload (`add_language_file`, `use_language`); the `Language` protocol domain and `rf-inspect lang` | done (guides: themes-and-languages.md, editing-layouts.md, inspecting.md). Later: rename and remove keys, plural forms, a key made from a plain text ("make this text translatable") |
| Parts of native widgets for tools: `NativeWidget::inspect` and `set_region` (the default comes from `access`), part hosts for widgets made of nodes (the timeline), parts in the inspector's tree, pick and highlight on parts, part properties and their CSS variables editable, `DOM.*` virtual children, `Renderfi.getParts` and `Renderfi.setPartProperty`, part selectors with `>>` in `rf-inspect find`, `click`, `parts` and `set-part`, parts in the C ABI; timeline, data grid, code editor, node graph, charts and the modeler's 3D view describe theirs | done (guides: inspecting.md, native-widgets.md, custom-widgets-modeler.md). Later: `waitFor` on parts, drag on parts, moving parts in the layout editor where a widget allows it |
| Node graph as its own crate (`rf-nodegraph`): nodes are real UI with any markup inside, ports placed by layout, wires styled by CSS and drawn in batches, pan and zoom with no layout, connect with port kinds and a validator, select, copy and paste, undo, minimap, controls, node toolbar, resizer, groups, controlled mode; three C functions for the view; 5,000 nodes stay under 0.3 ms per frame on the UI thread. The blocks it needed are public (`Viewport`, `links`, `rect_of`, `set_on`, `Children::changed`, `Painter::stroke_path`) | done (guide: node-graph.md) |
| Inspector: an Animations tab (each node's transitions and keyframe animations with the easing curve, timing, iteration, progress and the rule they come from; pause, 0.1x, 0.25x, 1x, a scrubber and replay on the animation clock, `Ui::set_animation_clock`, `seek_animations`, `replay_animations`, `animations`) and the `Animation` protocol domain | done (guide: inspecting.md) |
| Inspector: a Console tab: a log hook in the core (`rf_util::log`, `log_info!` ...: one atomic load while no tool listens), the UI's warnings and the changes that failed as log lines with their places, filters by level and text, a line that runs protocol calls and selectors (`$('button.primary')`; no script language); the `Log` domain and `rf-inspect log`, `eval` | done (guide: inspecting.md). Later: a history for the typed lines, a click on a CSS place opens the rule |
| Remote devices: an app on a phone (iOS, Android) profiled and inspected from the desktop. The protocol on a second listener (the device's 127.0.0.1 for a port forwarded over USB, or one address of the local network), a pairing code that is proved and never sent, sessions, limits on wrong codes; the profiler's records as a stream with a rate and a ring on the device (`rf_trace::stream`, `Collector::remote`); `rf-inspect-ui --connect HOST:PORT` with the inspector and the profiler (`rf_inspect_ui::Viewer`), `rf-inspect --connect` and `rf-inspect profile`; in debug builds, and in release builds only with the feature `remote-inspect` and `RF_INSPECT=remote` or `lan`; `scripts/remote_android.*`, `scripts/remote_ios.sh` | done on the desktop and in headless tests; **not run on a phone yet** (guide: inspecting.md, Remote devices; DESIGN.md 8.2.1). Later: discovery on the local network (DNS-SD), TLS or another encrypted channel, Perfetto export straight from the stream, the memory tab of the remote profiler, the app's picture from the GPU |
| Inspector in its own program: `rf-inspect-ui --connect PID` (tools/rf-inspect-ui) shows any app that serves the protocol, with the app's picture (`Page.captureFrame`: on request, scaled, only the box that changed, as runs) and the pointer over the picture going to the app; `rf_inspector::RemoteInspector` | done (guide: inspecting.md). Later: keys over the picture, the layout editor's drag from the palette into the picture, GPU render targets in the picture |
| Inspector: data bindings, like the developer tools of Vue and Solid: the bindings and handlers of the selected node with their expression, value, the signals they read (links) and their errors with the line; a Signals tab as a tree of paths with a search, live edits that keep the type (JSON for records and lists) through the normal write path with undo, the nodes that read a signal marked in the app (`Ui::set_highlight_nodes`), what a computed signal reads and how often it ran; a change log of every write with time, old and new value and source (handler with its line, Rust code, C API, thread, two-way binding, tool) in a ring, one branch per write while off (`Ui::set_signal_log`); the `Signals` protocol domain | done (guide: inspecting.md). Later: a timeline of writes per frame, watches in the tab |
| Test kit for other languages on the protocol; a CDP shim for Playwright | later |
| UI test driver (query by role/text/selector, click/type/drag, wait-for, screenshots) | done in Rust (`rf-testkit`) and over the protocol (`rf-inspect`); other languages later |
| App packaging: AppImage/Flatpak, MSI/MSIX, .app/.dmg; code signing notes | later |
| Crash reporting (minidumps), auto-update | later |
| Memory profiler: live byte counts per category (nodes, styles, layout, display lists, text, images, GPU memory per backend, CPU renderer caches, widgets), measured from capacities when asked and counted where big buffers are made; snapshots with details and their diff; leak hints from idle growth; the whole heap and allocations per frame and per zone with rf-trace's counting allocator (feature `alloc`); a Memory tab in the profiler; the `Memory` protocol domain and `rf-inspect memory`; `RF_MEMORY_LOG` | done (guide: memory.md). Later: fatmap's clip mask cache in the counts, audio, the inspector's own view |

## 5. Scripting

See [scripting.md](scripting.md) (the plan) and
[guide/scripting.md](guide/scripting.md) (what is done). The core has no
script language; a language is a generated binding (an rf-gen emitter) plus
a host outside the core.

| Scripting item | Status |
|---|---|
| AngelScript bindings generated by rf-gen (`bindings/angelscript`: registration, glue, `as.predefined`), all spec functions bound but 16 host-owned or native-only ones listed with reasons; a coverage test | done |
| Script sections in markup (`<script type="...">`, `src=`, in documents and components) and a script host registry for any language (`rfRegisterScriptHost`, `Ui::register_script_host`): load, unload, reload from text, actions call script functions, diagnostics with the line of the `.rfml` file, an owner per section, off in sandboxed documents unless the policy lists the type | done |
| The AngelScript host as a script host for `text/angelscript`; a live-script demo (a component's script in a code editor, applied as you type) | done (Linux) |
| Editor help from script hosts (`complete`, `hover`, `signature` in `RfScriptHostInfo` and `ScriptHost`): the code editor (`rfCodeEditorAttachScript`) and the language server (`rfRunLanguageServer`, signature help) ask the host of the code. The AngelScript host answers from its engine and a scanner of the text, with help to write native widgets (missing callbacks, "Implement missing members", a template) and the checklist of native widgets (`rfCheckNativeWidgets`, rf-contract) as warnings in the editor | done (Linux) |
| Compile stages of script hosts: `compile` (any thread) apart from `load`, a cache of artifacts (memory, a folder, the assets), builds ahead of time (`rfCompileScripts`, `rf-bundle pack --compile-scripts`), `<script defer>` and `<script async>` with actions that wait; AngelScript bytecode as the artifact | done (Linux) |
| AngelScript example host (`examples/angelscript`): plugins with owners, hot reload that keeps globals and widget state, script errors and build errors as diagnostics, a line-callback time limit; AngelScript fetched and pinned by `scripts/bootstrap_angelscript.sh` | done (Linux; macOS and Windows steps written, not tried) |
| Example scripts: hello, a native widget class, an editor plugin, the start of a modeler (dock, outliner, 3D viewport, properties); a headless test | done |
| QuickJS (JavaScript, TypeScript) as an emitter (`emit_quickjs.rs`: C++ glue and `renderfi.d.ts`) and an example host (`examples/quickjs`): sections and files as ES modules, type stripping that keeps the lines, the compile stage with bytecode in the cache, Promises once per frame, fetch with AbortController on cancel groups, completion from the declarations, a headless test and a benchmark | done (Linux; Windows script written, not tried) |
| QuickJS host: `--live`, a component's TypeScript section in a code editor beside it, applied as you type; the live editor is shared with the AngelScript host (`examples/scripting/live_editor.h`); the TypeScript subset is the one of `tsc` with `erasableSyntaxOnly` (as Node and Deno run it) | done (2026-11-30, guide: typescript.md) |
| More script hosts: Lua, Python, C# | held |
| Capability tags in the spec, checked by generated hosts; undo steps per owner | planned |

| C API item for bindings and script hosts | Status |
|---|---|
| Tree reads: parent, children, siblings, type, id, CSS selector queries, hit test, boxes (layout and screen), computed values, text | done (0.2) |
| Events in reflection (`rfGetEventInfo`, `event` lines in the spec, `RfEventDesc` for registered types) | done (0.2) |
| Node user data and a batched destroy callback; re-entrancy rules written down | done (0.2) |
| Batches (`rfApplyCommands`): 53 to 35 ns per property change from Rust, 820 to 45 ns from ctypes | done (0.2) |
| ABI hardening: `sType`/`pNext` on every struct that can grow, pointer kind, id, pressure, tilt and a timestamp in `RfInputEvent`, `rfGetProcAddress`, an extension list, reserved enum ranges | done (0.2) |
| ABI manifest in CI (`spec/renderfi.abi`, a C compile check, a version and a note for every change) | done (0.2) |
| Swift wrapper generated by rf-gen (`examples/swift`) | done (0.2), to be tried on a Mac |
| A whole app from C: apps, windows (size, place, visibility, focus, fullscreen, popups), `rfRun` and `rfPollEvents`/`rfRenderWindow`, wake-ups from any thread, app and window events, the clipboard, file dialogs, `rfEnableWidgets`, the profiler; windowed examples in C, C++, Python and Swift | done (0.2.3); Swift to be tried on a Mac |
| Docking and node graph from C; GPU render target callbacks from C | planned |
| Reflected commands (actions a node accepts), a synchronous event hook to cancel a default action, text direction and caret affinity in the text layout calls | planned |
| One string lifetime rule with the copy emitted by every binding | planned |

## 6. Speed targets (to measure and keep in CI)

- Cold start to first frame: under 50 ms for a modeler-sized app. Met on
  Linux with Vulkan (`docs/perf-log.md`): hello 24 ms, an app shell of
  about 1,000 elements 32 ms, from the start of the process, with
  the files in the page cache. Of that the Vulkan driver takes 17 ms
  (open: make the device on a second thread while the UI is built). Open:
  the same numbers on Windows and macOS, and from a cold page cache.
- Idle: zero CPU and GPU work. Kept by the frame clock: no frame events
  and no timer while nothing animates (test `an_idle_window_gets_no_frame_events`).
- Input to screen: under two display frames. Measured on Wayland at
  240 Hz (`latency_bench`): Vulkan 7.5 ms (it was 23 ms with the 8 ms
  timer and FIFO), CPU renderer 7.5 ms; the first frame after a pause
  4 ms. Open: the same numbers on Windows and macOS, and at 60 Hz.
- CPU renderer: a hover or a click under 4 ms of render time at 3840x2160,
  scale 2. Done: 0.2 ms (damage regions, `cpu_bench`). Open: a drag that
  changes a large box with round clips (17 ms), a DXGI swapchain for CPU
  frames on Windows, partial updates on macOS, damage for the GPU
  backends; two changes in fatmap (clip masks of the clip's size, a
  scissor).
- Hover, click, scroll: under 0.2 ms of UI work in typical apps.
- Typing in big documents and terminals: cost proportional to the change.
  The display list follows the change too now (kept pieces, DESIGN 2.5):
  a typing frame of a 200x60 terminal is 0.07 ms of UI work.
- A page of 20 cards (about 190 nodes each, pictures, text, nested flex
  and a nested list) that lands at the end of a feed: under 4 ms of UI
  work (`examples/feed_bench.rs`, `docs/perf-log.md` section 27). Met
  with `content-visibility: auto` on the cards (3.5 ms: what is inside a
  card out of view is not styled or laid out) and with a virtual repeat
  (0.2 ms). Open: a plain repeat styles and lays out every new node
  (13 ms), and a change above many cards moves all their boxes.
- Memory: a hello-world window under 30 MB resident.
- Binary: a hello-world app under 10 MB with fonts.
- Measured on 2026-11-27 (`bench/`, against Electron, Qt Quick, Slint and
  egui): hello 7.2 MB (met), 43 MB resident on Vulkan, 21 MB on the CPU
  renderer (Vulkan: open), idle zero (met), start 33 ms with only the
  needed Vulkan driver but 190 ms when the loader also loads an unused
  NVIDIA driver (fixed since: that driver is not loaded, see the first
  point), live charts 0.92 ms per frame (open: canvas drawings rebuilt
  per sample).
- Memory of hello on Vulkan, looked at by mapping (`docs/perf-log.md`):
  39 MB resident, of which 26 MB is the Vulkan driver and what it loads
  (libLLVM alone 15 MB) and about 11 MB is renderfi's (the program 5.7
  MB, private memory 5 MB). The 30 MB target needs a driver without LLVM
  or the CPU renderer; renderfi's own share is what we can lower.

## 7. Next (from the architecture review, docs/reviews/2026-11-27-architecture.md)

| Item | Status |
|---|---|
| Frame clock from the display; optional render thread (review 5) | done and measured on Wayland; X11 runs on its timer under XWayland, the Present path is to be run on a real X server; written and type-checked for Windows and macOS, to be run there |
| Frame clock, next: late frame starts on X11, Windows and macOS (they need the display's report of shown frames: Present CompleteNotify for our own pixmaps, DXGI frame statistics, `CAMetalDisplayLink`); `CVDisplayLink` before macOS 14 (a timer now); one GPU device for several windows with render threads (a queue lock); GPU time of tools apart with a render thread | next |
| Selector invalidation sets, ancestor filter, memory per node, node id blocks (review 11, 12, 18) | done: 51,026 nodes and 2,003 rules, a class on the root 645 ms to 54 ms, inserting a row 31 ms to 0.26 ms; a plain box 1,516 to 376 bytes (DESIGN.md §2.5.2). Later: style groups shared one by one, a smaller `Node` |
| Benchmark suite against Electron, Flutter, Qt Quick, Slint, egui (review §5) | in progress |
| UI Automation (Windows) and NSAccessibility (macOS) bridges (review 13) | written; needs a run with real screen readers (docs/screen-reader-tests.md) |
| Decide the text stack: OS shapers through rf-syslib, Indic, variable fonts (review 8) | planned |
| Host engines bring their own GPU device; texture import with sync; gamepad; tear-off panels (review 9) | planned |
| Markup hot reload that keeps node ids (review 14) | planned |
| Animation control and finished events (review 16) | planned |
| Reads from other threads through a frame snapshot (review 19) | planned |
| SVG gaps (review 21, docs/reviews/2026-11-28-svg-gaps.md): clipPath, mask, `<style>`, filters on the effect layers, patterns, markers, embedded images, text, CSS variables from the node; open: SVG written inline in markup, SMIL | done |
| Thumbnail grid with a decode budget (review 22) | later |
| `dist` build profile for shipping (review 15) | done |
| Cargo features for slim builds: core switches, widget groups, image decoders, tools, a slim C library; `scripts/check_features.sh`; a game HUD example on the core alone | done |
| fatmap through a bootstrap script instead of a submodule | done |

## 8. Reactive state: signals (built)

[design/reactive-state.md](design/reactive-state.md) makes the data bindings of
today (`{path}`, `set_data`, `set_list`) into signals in the core: named
values that know who reads them (properties, expressions, repeats, `<show>`,
CSS variables, native widgets, watches), flushed once per frame into the
incremental pipeline with no virtual DOM. Markup gets small, pure expressions
(`{count * 2}`, `{a ? "x" : "y"}`, a few built-ins; safe in sandboxed
documents), two-way `value={bind form.name}`, `<show when>`, component
`state=` and `bind` props. Code in every language watches signals through
six C functions, with sugar per binding (typed handles in Rust and C++,
`@Signal` in Swift, descriptors in Python).

Status: built (2026-11-29). The guide page is [guide/state.md](guide/state.md),
the numbers are in [perf-log.md](perf-log.md). Open: a native widget as a
reader of a signal (a widget binds a property today); following single fields
of a list in list functions; the Swift sugar is not compiled on Linux.

## 9. Components with no node of their own (approved)

[design/components-unscoped.md](design/components-unscoped.md) proposes a second
kind of markup component, made like a React component: no host node and no
style scope, so the CSS of a ported web app styles its inside. Props are
expressions of the caller, slots keep the caller's scope, and the tree is the
same as for written-out markup. The document covers markup, the Rust and C
API, the script hosts, the tools, the move of the port, and a build plan in
phases.

Status: approved (2026-12-01). Phase 1 (markup) is built: the guide page is
[guide/components.md](guide/components.md), and part 15 of the design says what
works. Next: state and tools (phase 2), the API for code (phase 3), scripts
(phase 4).
