# Environment variables

renderfi reads some environment variables whose names start with `RF_`. A variable changes a default, so that you can try something with no code change: another renderer, a log, the developer tools.

This page lists every variable. The list is made from one table in the code (`rf_util::env::VARS`), and a test fails when the page and the table differ.

## The rules

- **The API wins.** Each variable mirrors an API (the "API" column). A value that the app sets through the API is used, and the variable is only the default. Variables with no setting of their own have `rf_util::env::set`, which gives a variable a value for this process only.
- **One parser.** Every variable is read by `rf_util::env`, so the same words work everywhere.
  - A flag is on with `1`, `true`, `yes` or `on`. It is off with `0`, `false`, `no`, `off`, or an empty value. Letter case does not count.
  - A number is a number: `RF_MAX_FPS=30`.
  - A list has commas (or spaces) between its words: `RF_INSPECT=window,tcp`.
  - A choice is one word of a set: `RF_RENDERER=cpu`.
- **A wrong value is reported.** A value that does not fit gives one line on stderr. The line names the variable, the value and what is allowed. The variable then counts as not set.
- **`AppOptions::default()` reads nothing.** In Rust, `rf_app::AppOptions::default()` is the same in every environment. `AppOptions::from_env()` reads `RF_RENDER_THREAD` and `RF_PRESENT_MODE`. `AppWindow::open` uses `from_env`, so the variables work in an app that sets no options.
- **Many variables are read once**, at the first use. Set them before the app starts (or call `rf_util::env::set` first thing in `main`).
- **The prefix `RF_` belongs to the library.** The example apps use their own prefix for their own settings: `VTERM_FONT`, `SHOWCASE_DEMO`, `NODEGRAPH_NODES`, `MODELER_LAYOUT`.

```rust
// from: crates/renderfi/examples/guide_trouble.rs#env-api
    // the API twin of a variable with no setting of its own
    rf_util::env::set("RF_MAX_FPS", Some("30"));
    assert_eq!(rf_util::env::number::<u32>("RF_MAX_FPS"), Some(30));
    rf_util::env::set("RF_MAX_FPS", None);

    // an app reads its own variables with the same parser
    let verbose: bool = rf_util::env::on("MYAPP_VERBOSE");
    let size: Option<f32> = rf_util::env::number("MYAPP_FONT_SIZE");
```

## The variables

<!-- the tables below are made from rf_util::env::VARS; RF_GUIDE_SYNC=1 cargo test -p rf-util writes them new -->

### The library

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_ACCESSIBILITY` | `1` or `0` | on when a screen reader asks | `rf_access::Options::force` | `0` keeps the bridge to screen readers off. `1` starts it at once, also when no screen reader runs. |
| `RF_ASSETS_DIR` | a path | not set | `Ui::set_assets` | A folder that asset files come from first, with hot reload. The shipped assets come after it. For editing an app's files while it runs. |
| `RF_ATLAS_BUDGET_MB` | a number | the device profile's (64; 40 on a small device) | `BuilderOptions::atlas_budget` | The megabytes of GPU atlas pages of glyphs and paths before they are dropped and drawn again. |
| `RF_BLUR_SIGMA` | a number | 4 | `BuilderOptions::blur_sigma` | The largest standard deviation in texels of one pass of a GPU blur (1 to 4). Less than 4 blurs a smaller picture: a little less smooth. |
| `RF_COLOR_SCHEME` | `dark`, `light` | the system's | `Ui::set_preferred_color_scheme` | The color scheme, whatever the system says: `@media (prefers-color-scheme)` follows it, and so do the example apps' skins. |
| `RF_CPU_CACHE_MB` | a number | 96 | `rf_util::env::set` | The most megabytes of clip masks that the CPU renderer keeps from one frame for the next. |
| `RF_CPU_THREADS` | a number | one per CPU core | `Renderer::with_options` (`cpu_threads`) | The threads of the CPU renderer when the app asks for the default. `1` renders on the calling thread. |
| `RF_DEVICE_PROFILE` | `low`, `normal`, `high` | from the memory of the device | `BuilderOptions::profile` | The device profile of the GPU renderers: the budgets for pictures, glyphs and kept layers, and on `low` 3D scenes without multisampling and animations at 60 frames a second. See docs/device-profiles.md. |
| `RF_FRAME_CLOCK` | `timer`, `early`, `off` | the display's frame events | `rf_util::env::set` | `timer`: a timer at the refresh rate in place of the display's events. `early`: frames start at the display's frame, never later. `off`: no pacing. |
| `RF_GLASS_REDUCED` | `1` or `0` | the device profile's (0; 1 on a small device) | `BuilderOptions::glass_reduced` | `1`: the GPU renderers draw the glass material (`material: liquid-glass`) with less work: no dispersion and a smaller blur. `0`: the full glass, also on a small device. |
| `RF_GPU_LINES` | `1` or `0` | 1 | none | `0`: strokes of paths that change every frame go through the sprite atlas instead of GPU line pieces (to compare). |
| `RF_LANG` | text | the system's | `Ui::set_locale` (`language`) | The languages of the UI as if the system had them, best liked first: `de-AT,en`. The UI shows the language table that matches best. |
| `RF_LAYER_BUDGET_MB` | a number | the device profile's (256; 48 on a small device) | `BuilderOptions::layer_budget` | The megabytes of GPU textures that kept layers may hold. |
| `RF_LOCALE` | text | the system's regional format | `Ui::set_locale` (`format`) | The locale of numbers and dates as if it were the system's regional format: `de-AT`. |
| `RF_MAX_FPS` | a number | the display's rate | `AppOptions::max_animation_fps` | The most frames per second for animations (1 to 1000). Input still gets every display frame. On macOS it also caps the display's frame events. |
| `RF_MODE` | `release`, `debug`, `editor` | debug in a debug build, else release | `Ui::set_mode` | The mode the UI starts in. Debug mode turns the developer tools on. |
| `RF_PICTURE_BUDGET_MB` | a number | the device profile's (a part of the GPU's memory) | `BuilderOptions::picture_budget` | The megabytes of GPU atlas pages that pictures may take before the pages drawn least recently are used again. |
| `RF_PICTURE_DENSITY` | a number | the screen's | `BuilderOptions::picture_density` | The most device pixels per logical pixel a large picture is kept at on the GPU (`2`: on a screen with 3, a photo has two thirds of its pixels and is stretched). Less memory, more GPU time. `0`: no limit. |
| `RF_PLATFORM` | `auto`, `headless`, `wayland`, `x11`, `macos`, `windows`, `ios`, `android`, `web` | auto | `Platform::headless`, `rf_app::run_on` | The window system to use. `headless` opens no window: for tests and servers. |
| `RF_PRESENT_MODE` | `low-latency`, `vsync`, `immediate` | vsync | `AppOptions::present_mode` | How frames go to the display. |
| `RF_RENDERER` | `vulkan`, `metal`, `d3d12`, `webgpu`, `cpu` | the best one that works | `Renderer::cpu`, `Renderer::new` | The renderer of a window. `cpu` needs no GPU. |
| `RF_RENDER_THREAD` | `1` or `0` | 0 | `AppOptions::render_thread` | Record and present on a render thread. |
| `RF_SCALE` | a number | the screen's | `Ui::update` with the scale of your choice | The scale factor of windows on X11 (1, 1.5, 2). |
| `RF_SCENE_SAMPLES` | a number | the device profile's (4; 1 on a small device) | `BuilderOptions::scene_samples` | The most samples per pixel of a 3D scene on the GPU: `4`, or `1` for no multisampling. |
| `RF_SCROLLBAR_JUMP` | `1` or `0` | the system's | `Platform::inject_appearance` | A click on a scroll bar track jumps to that place (`1`) or pages (`0`). |
| `RF_SMOOTH_WHEEL` | `1` or `0` | 1 | `Ui::set_scroll_config` (`smooth_wheel`) | `0`: a wheel notch jumps to its place at once. `1`: the view glides there. |
| `RF_SUBPIXEL` | `unknown`, `none`, `rgb`, `bgr`, `vrgb`, `vbgr` | the screen's | `Ui::set_subpixel_order` | The order of the color stripes of the screen, for LCD text. `none` gives gray text. |

### Developer tools and logs

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_AUDIO_LOG` | `1` or `0` | 0 | `rf_util::env::set` | rf-audio prints what its devices and streams do. |
| `RF_GPU_BACKGROUND` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_background_clears` | `0`: an opaque rectangle over the whole window is drawn, not taken as the clear color: the picture is the same (to compare). |
| `RF_GPU_LAYER_PARTS` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_layer_parts` | `0`: a layer much larger than the window, inside a transform, is drawn in full (up to 8192 pixels), not only the part that can show (to compare). |
| `RF_GPU_MERGE_PASSES` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_merge_passes` | `0`: under backdrop filters each cut of the page is a render pass of its own: the picture is the same (to compare). |
| `RF_GPU_PICTURE_TILES` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_picture_tiles` | `0`: a large picture is one tile as large as an atlas page, not small tiles in small pages: the picture is the same (to compare). |
| `RF_GPU_RETAIN` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_keep` | The GPU renderers keep the instances of the parts of a frame that did not change, and draw again only the pixels that changed. `0` builds and draws every frame in full: the picture is the same. |
| `RF_GPU_SHADOW_HOLES` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_shadow_holes` | `0`: a shadow under its box is one quad over the whole box, not strips around it: the picture is the same (to compare). |
| `RF_GPU_SHEETS` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_layer_sheets` | `0`: every small effect layer has a texture and a render pass of its own, not a part of a shared sheet: the picture is the same (to compare). |
| `RF_GPU_STRETCH_PICTURES` | `1` or `0` | 1 | `rf_render::gpu::Builder::set_stretched_pictures` | `0`: a small picture in a large box is scaled to the box on the CPU and kept that large, not kept small and stretched by the GPU (to compare). |
| `RF_HTTP_CACHE` | `1` or `0` | 1 | `rf_net::Client::cache`, `rf_http::Request::cache` | `0`: the HTTP cache of the process keeps nothing, so every request goes to the server. It tells whether a wrong answer comes from the cache. |
| `RF_HTTP_REUSE` | `1` or `0` | 1 | none | `0`: every HTTP request makes a new connection and closes it, as before connections were kept (Linux, libcurl). To measure what kept connections save, and to tell whether a failure comes from a connection that was used again. |
| `RF_INSPECT` | a list of `0`, `1`, `tcp`, `open`, `window`, `panel`, `no-panel`, `remote`, `lan`, `connect` | on in debug and editor mode | `rf_app::tools::Tools`, `rf_inspector::Options` | The inspector and the inspection protocol. `0`: both off. `1`: both on, also in a release build that allows it. `tcp`: the protocol listens on TCP, not on a Unix socket. `open`: the panel is open at the start. `window` or `panel`: open, in its own window or in a panel of the app. `no-panel`: the protocol without the panel. `remote`: tools on another computer can attach with the pairing code the app shows, through a port forwarded over USB (the app listens on its own 127.0.0.1). `lan`: the same over the local network (the app listens on its Wi-Fi address; the traffic is not encrypted). `connect`: the app listens nowhere and dials the desktop tool at `RF_INSPECT_HOST` (`rf-inspect-ui --listen`), proving `RF_INSPECT_KEY`. All three only in a debug build, or in a build with rf-app's feature `remote-inspect`. |
| `RF_INSPECT_BIND` | text | the address of the default route | `rf_inspect::Remote::bind` | With `RF_INSPECT=lan`: the address of this device that the remote listener binds (`192.168.1.20`). Never all addresses. |
| `RF_INSPECT_DIR` | a path | `$XDG_RUNTIME_DIR/renderfi-inspect` | `rf_inspect::ServerOptions::dir` | The folder where apps that can be inspected write their endpoint files. |
| `RF_INSPECT_HOST` | text | not set | `rf_inspect::Connect::host` | With `RF_INSPECT=connect`: `host:port` of the desktop tool that the app dials, as `rf-inspect-ui --listen` prints it (`192.168.1.20:47816`; without a port 47816). Only an address of the device or of the local network. |
| `RF_INSPECT_KEY` | text | not set | `rf_inspect::Connect::key` | With `RF_INSPECT=connect`: the key that `rf-inspect-ui --listen` printed (at least 16 characters). It is never sent: the app and the tool prove that they know it. |
| `RF_INSPECT_PORT` | a number | 47815 | `rf_inspect::Remote::port` | With `RF_INSPECT=remote` or `lan`: the TCP port of the remote listener. |
| `RF_LAYOUT_CHECKS` | `1` or `0` | 1 | `rf_util::env::set` | The layout ends a change at the first node that keeps its size. `0` lays out every node above a change up to a box of a fixed size: the layout is the same. |
| `RF_MEMORY_LOG` | a number | off | `Ui::set_memory_log` | Print the memory use every so many seconds (`1` means every 5 seconds). |
| `RF_PAINT_CULL` | `1` or `0` | 1 | none | `0`: nothing is left out of a display list for the clip around it: every node that is shown is in the list, in view or not. It tells whether a wrong picture comes from a node that was left out. |
| `RF_PAINT_FLAT` | `1` or `0` | 0 | `rf_util::env::set` | Build every display list in one piece, with no kept pieces. It tells whether a wrong picture comes from a kept piece. |
| `RF_PAINT_MOVES` | `1` or `0` | 1 | none | A kept run of children that only scrolled by whole pixels is used again with an offset; the picture is the same. `0` records it again (to measure). |
| `RF_PAINT_RUNS` | `1` or `0` | 1 | none | `0`: long child lists are not kept in runs of children in the display list (to measure). |
| `RF_PART_REPORT` | `1` or `0` | 0 | `Ui::set_part_reach_report` | Report the rules of page and app sheets that reach the inner parts of built-in widgets (`body * { padding: 0 }` on the field of a date picker): once per rule, part and widget, in the log (source `css`) and in `Ui::rules_reaching_parts`. |
| `RF_PLATFORM_LOG` | `1` or `0` | 0 | `rf_util::env::set` | rf-platform prints what the window system says. |
| `RF_PROFILE` | `0`, `1`, `open`, `window`, `panel` | 0 | `rf_profiler::Options::background` | The profiler records from the start. `open`, `window` and `panel` also show it. |
| `RF_RENDER_LOG` | `1` or `0` | 0 | `rf_util::env::set` | The renderers print what they choose: the device, the swapchain, the present mode. |
| `RF_SHOW_DAMAGE` | `1` or `0` | 0 | `rf_util::env::set` | The CPU renderer tints what it drew again in each frame. |
| `RF_SHOW_FPS` | `1` or `0` | 0 | `rf_util::env::set` | Print the frames per second of each window once a second. |
| `RF_STARTUP_TRACE` | `1` or `0` | 0 | `rf_trace::startup` | Print where the time from the start of `main` to the first frame went. |
| `RF_TOOLS` | `1` or `0` | on with `RF_MODE=debug` or `editor` | `rf_app::tools::install` | `1` puts the developer tools into every app window with no code. `0` keeps them out. |
| `RF_TRACE_CLOCK` | `tsc`, `instant` | tsc where the CPU has a steady one | `rf_util::env::set` | The clock of trace records. `instant` uses the system clock. |

### Platforms and renderers

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_D3D12_DEBUG` | `1` or `0` | 0 | `D3d12Options::debug` | Direct3D 12: turn the debug layer on. |
| `RF_D3D12_SHADER_CACHE` | `1` or `0` | 1 | `rf_util::env::set` | Direct3D 12: `0` does not keep compiled shaders on disk. |
| `RF_D3D12_WARP` | `1` or `0` | 0 | `rf_util::env::set` | Direct3D 12: use the software device (WARP). |
| `RF_METAL_FAST_MATH` | `1` or `0` | 1 | `rf_util::env::set` | Metal: `0` compiles the shaders without fast math. |
| `RF_VULKAN_ALL_DRIVERS` | `1` or `0` | 0 | `rf_util::env::set` | Vulkan: load every installed driver, also the ones for GPUs that are not in the machine. |
| `RF_VULKAN_VALIDATION` | `1` or `0` | 0 | `VulkanOptions::validation` | Vulkan: turn the validation layers on. |
| `RF_WIN32_FIBERS` | `1` or `0` | 1 | `rf_util::env::set` | Windows: `0` runs the message loop on the app's stack. The app then does not draw during a resize. |

### The example apps

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_SKIN` | `default`, `harbor`, `mono`, `slate`, `platform` | default | `rf_widgets::skin::set` | The showcase and the skins app: the widget skin. |
| `RF_SKIN_FILE` | a path | not set | `rf_widgets::skin::set_file` | The skins app: a skin from a CSS file. The file loads again when it changes. |
| `RF_STORE_DIR` | a path | `renderfi-store-sync` in the temporary folder | none | The store_sync example: the folder where it keeps its data. |
| `RF_SYSTEM_FONTS` | `1` or `0` | 1 in the showcase, 0 in the skins app | `Ui::enable_system_fonts` | The showcase and the skins app: use the fonts of the system too (color emoji, other scripts). |
| `RF_VERBOSE` | `1` or `0` | 0 | none | The modeler, the node graph and the terminal print what they do (the renderer, frame times). |

### Tests, benchmarks and examples

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_ALL` | `1` or `0` | 0 | none | The template equivalence test of renderfi goes on after a failure and prints each reduced case. |
| `RF_AUTOCLOSE_MS` | a number | not set | `rf_app::auto_close` | Close the app after this many milliseconds. For checking a window with no person there. `rf_app::run` and `rfRun` read it. |
| `RF_BENCH_FULL` | `1` or `0` | 0 | none | The CPU benchmark runs every scene at every size. |
| `RF_BENCH_SECONDS` | a number | 10 | none | The profiler's open_bench example records this many seconds in the background before it opens the viewer. |
| `RF_BENCH_WAIT_MS` | a number | 3 | none | The wait of one frame in the profiler's open_bench example, in milliseconds. |
| `RF_BENCH_ZONES` | a number | 300 | none | The zones per frame of the app in the profiler's open_bench example. |
| `RF_BLESS` | `1` or `0` | 0 | none | Tests write their golden files new and do not compare. Look at the difference before you commit. |
| `RF_CASES` | a number | set by each test | none | How many random cases the random tests run. |
| `RF_COSTS` | text | all pages | none | The frame cost measurement of rf-vulkan (frame_costs) runs only the pages named: `feed,glass`. |
| `RF_COSTS_COMPARE` | text | now | none | The frame cost measurement of rf-vulkan measures these variants of the renderer in turns: `now,whole-shadows`. The test file lists them. |
| `RF_COSTS_OUT` | a path | not set | none | The frame cost measurement of rf-vulkan writes a picture of each page into this folder. |
| `RF_COSTS_ROUNDS` | a number | 1 | none | The frame cost measurement of rf-vulkan measures each variant this many times and prints its best time. |
| `RF_DRIVER_LOG` | `1` or `0` | 0 | none | The app driver of `rf_app::testing` prints why each loop turn happens. |
| `RF_DUMP` | `1` or `0` | 0 | none | The modeler example of renderfi prints its node tree. |
| `RF_FEED_SAMPLED` | `1` or `0` | 0 | none | The feed benchmark of renderfi (feed_bench) lets a sampler that is not its parent read its stacks (Linux: eu-stack -p). |
| `RF_FEED_ZONES` | `1` or `0` | 0 | none | The feed benchmark of renderfi (feed_bench) prints every trace zone and the frame report of each case. |
| `RF_FRAMES` | text | all | none | The guard against hidden work of renderfi looks at these kinds of frames alone: their numbers, with commas (`2,4`). |
| `RF_FULL` | `1` or `0` | 0 | none | The template equivalence test of renderfi also prints the failing case as it was before the reduction. |
| `RF_FUZZ_DUMP` | `1` or `0` | 0 | none | The document fuzz test of renderfi prints the document of each case. |
| `RF_GPU_KEEP` | `1` or `0` | 0 | none | The GPU tests keep their pictures, also when they pass. |
| `RF_GUIDE_SYNC` | `1` or `0` | 0 | none | The guide tests write the code blocks of the guide pages new from the examples (and this page's tables from the variable table). |
| `RF_HW_TRACE` | `1` or `0` | 0 | none | The guard against hidden work of renderfi prints the numbers of each frame it draws. |
| `RF_INSPECTOR_SHOTS` | a path | not set | none | The inspector binding tests write the panel and the app as PNG files into this folder. |
| `RF_INTERACT_ALLOCS` | `1` or `0` | 0 | none | The interaction benchmark of renderfi prints the allocations per frame of each part of the frame. |
| `RF_INTERACT_COUNT` | a number | 2000 | none | The interaction benchmark of renderfi: how many items its long list has. |
| `RF_INTERACT_FRAMES` | a number | 120 | none | The interaction benchmark of renderfi: how many frames each case runs. |
| `RF_INTERACT_PLAIN` | `1` or `0` | 0 | none | The interaction benchmark of renderfi uses only core nodes: no select and no slider. |
| `RF_INTERACT_ZONES` | `1` or `0` | 0 | none | The interaction benchmark of renderfi prints the trace zones of a frame. |
| `RF_KNOWN` | `1` or `0` | 0 | none | The random UI test of renderfi also uses the values of bugs it found before. |
| `RF_LATENCY_MS` | a number | 3000 | none | The latency benchmark of rf-app: how long it runs. |
| `RF_LATENCY_SCENE` | text | anim | none | The latency benchmark of rf-app: the scene. |
| `RF_LIST_FRAMES` | a number | 400 | none | The list benchmark of renderfi (list_bench): how many frames each case runs. |
| `RF_LIST_ROWS` | a number | 1000 | none | The list benchmark of renderfi (list_bench): how many rows the list has. |
| `RF_LOAD_NODES` | a number | 2000 | none | The load benchmark of renderfi: how many nodes. |
| `RF_LOAD_REPS` | a number | 9 | none | The load benchmark of renderfi: how many runs. |
| `RF_LOAD_TRACE` | `1` or `0` | 0 | none | The load benchmark of renderfi and the thumbnails example record a trace. |
| `RF_NET_TEST_URL` | text | a public HTTP/2 server | none | The internet test of rf-net (`reuse.rs`, ignored by default) loads this https URL to check TLS and HTTP/2. |
| `RF_ONLY` | a number | not set | none | The random UI test of renderfi runs only the case with this number. |
| `RF_PAGE_DARK` | `1` or `0` | 0 | none | With RF_PAGE_PNG: the picture is in the dark color scheme. |
| `RF_PAGE_DUMP` | `1` or `0` | 0 | none | The web-parity app's page test prints the tree of the page. |
| `RF_PAGE_PNG` | text | not set | none | The web-parity app's page test writes the picture of the whole page at the phone's width to this PNG file. |
| `RF_POINTER_LOCK` | `1` or `0` | 0 | none | The window example of rf-platform locks the pointer. |
| `RF_PROBE` | text | not set | none | The web probe test of renderfi runs only the probes whose file name has this text, and prints what it found. |
| `RF_PROBE_PNG` | text | not set | none | With RF_PROBE: the web probe test also writes the picture of each probe it runs to this PNG file. |
| `RF_RECORD` | a path | not set | `rf_testkit::Recorder` | rf-testkit writes the steps of a test to this file. |
| `RF_REDUCE` | `1` or `0` | 1 | none | `0`: the guard against hidden work of renderfi prints a failing page as it is, not the smallest page that still fails. |
| `RF_SCALE_ALLOCS` | `1` or `0` | 0 | none | The scale benchmark of renderfi counts the callers of each allocation (slow). |
| `RF_SCALE_DENSITY` | a number | 3 | none | The scale benchmark of renderfi: device pixels per CSS pixel. |
| `RF_SCALE_DOC` | `1` or `0` | 0 | none | The scale benchmark of renderfi: the document scrolls, not a box in it. |
| `RF_SCALE_FRAMES` | a number | 480 | none | The scale benchmark of renderfi: how many frames of flinging each length runs. |
| `RF_SCALE_N` | text | 10,50,100,200,400 | none | The scale benchmark of renderfi: the numbers of cards, with commas. |
| `RF_SCALE_PAGE` | a path | not set | none | The scale benchmark of renderfi flings this page instead of its own. |
| `RF_SCALE_TOUCH` | `1` or `0` | 0 | none | The scale benchmark of renderfi changes a class on one node in every frame. |
| `RF_SCALE_ZONES` | `1` or `0` | 0 | none | The scale benchmark of renderfi prints the trace zones per frame. |
| `RF_SECONDS` | a number | 900 | none | The random UI test of renderfi stops after this many seconds. |
| `RF_SEED` | a number | set by each test | none | The seed of the random tests. A failing test prints the seed to run again. |
| `RF_SHOT_DIR` | a path | not set | none | The modeler's GPU picture tests write their GPU and CPU pictures into this folder. |
| `RF_STEPS` | a number | 12 | none | The template equivalence test of renderfi: how many steps each random case has. |
| `RF_TREE_PNG` | `1` or `0` | 0 | none | The tree picture tests of rf-widgets write their pictures as PNG files. |
| `RF_VIDEO_TEST_SOURCE` | text | not set | none | The GStreamer test of rf-video decodes this file or URL and prints what it found. |
| `RF_VT_FRAMES` | `1` or `0` | 0 | none | The showcase view transition test writes its frames as PNG files to out/view-transition. |
| `RF_WEB_ALLOCS` | `1` or `0` | 0 | none | The web page benchmark of renderfi counts the callers of each allocation, per case (slow). |
| `RF_WEB_CSS` | text | not set | none | The web page benchmark of renderfi adds these rules at the end of the sheet, to try what a rule costs. |
| `RF_WEB_FEED` | a number | 40 | none | The web page benchmark of renderfi: how many rows the repeat has. |
| `RF_WEB_FRAMES` | a number | 120 | none | The web page benchmark of renderfi: how many frames each case runs. |
| `RF_WEB_PLAIN` | `1` or `0` | 0 | none | The web page benchmark of renderfi uses inline styles without var(), to see what var() costs. |
| `RF_WEB_ROWS` | a number | 150 | none | The web page benchmark of renderfi: how many rows the table has. |
| `RF_WEB_SHAPES` | `1` or `0` | 0 | none | The web page benchmark of renderfi adds page rules for the shapes inside the svg icons. |
| `RF_WEB_WARNINGS` | `1` or `0` | 0 | none | The web page benchmark of renderfi prints up to 100 warnings of the page. |
| `RF_WEB_ZONES` | `1` or `0` | 0 | none | The web page benchmark of renderfi prints the time of each trace zone per frame. |
| `RF_WPT_DUMP` | `1` or `0` | 0 | none | The web platform tests of renderfi print the node tree of each page. |
| `RF_WPT_ONLY` | text | not set | none | The web platform tests of renderfi run only the pages whose path has one of these words (commas between them). |
| `RF_WPT_VERBOSE` | `1` or `0` | 0 | none | The web platform tests of renderfi print every failing check. |
| `RF_WPT_WRITE` | `1` or `0` | 0 | none | The web platform tests of renderfi write the file of expected failures new. Look at the difference first. |

### The build

| Variable | Values | Default | API | What it does |
|---|---|---|---|---|
| `RF_BUILD_VERBOSE` | `1` or `0` | 0 | none | The build script of fatmap-sys prints the compiler commands. |
| `RF_CHECK_ONLY` | `1` or `0` | 0 | none | The build script of fatmap-sys compiles no C++ (for `cargo check` and clippy on machines with no C++ compiler). |

<!-- end of the tables -->

## Variables of the scripts

The scripts in `scripts/` read a few variables of their own. They are not read by the library. The Windows twins of a script (`.ps1`, `.cmd`) read the same variables:

| Variable | Read by | What it does |
|---|---|---|
| `RF_TOOLCHAIN_BIN` | `check-apple.sh`, `check_windows.sh`, `web_env.sh` | The `bin` folder of the Rust toolchain that has the targets of the other systems. |
| `RF_WINDOWS_TARGET` | `check_windows.sh` | The Windows target to check. |
| `RF_WEB_NAME`, `RF_WEB_PROFILE` | `build_web.sh` | The folder name and the Cargo profile of a web build. |
| `RF_NATIVE_CARGO` | `test_web.sh` | The cargo that builds the native tools of the web tests. |
| `RF_AS_WORK` | the AngelScript example host | The work folder of its test run. |
