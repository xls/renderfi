//! The `RF_*` environment variables: one table and one parser.
//!
//! Every variable that renderfi code reads is in [`VARS`], with its kind,
//! its default, the API it mirrors and one line of text. The guide page
//! `docs/guide/environment.md` is made from the table (a test keeps the
//! two the same). Code reads a variable only through the functions
//! here, so every variable is parsed in the same way:
//!
//! - [`flag`]: `1`, `true`, `yes`, `on` are on. `0`, `false`, `no`, `off`
//!   and an empty value are off.
//! - [`number`]: a number.
//! - [`list`]: words with commas or spaces between them.
//! - [`parsed`]: one word of a set, read by the caller's own parser.
//! - [`text`]: any text (a path, a name).
//!
//! A value that does not fit gives one warning on stderr. The warning
//! names the variable, the value and what is allowed. The variable then
//! counts as not set.
//!
//! # The API wins
//!
//! A variable is the default of a setting, for trying something with no
//! code change. Each one mirrors an API ([`Var::api`]), and what the
//! app sets through the API wins. [`set`] is the API for the variables
//! with no setting of their own: it gives a variable a value for this
//! process, with no change of the real environment (which is not safe
//! to change while threads run).
//!
//! ```
//! use rf_util::env;
//! env::set("RF_MAX_FPS", Some("30"));
//! assert_eq!(env::number::<u32>("RF_MAX_FPS"), Some(30));
//! env::set("RF_MAX_FPS", None);
//! ```

use std::str::FromStr;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// What kind of value a variable takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// On or off ([`flag`]).
    Flag,
    /// A number ([`number`]).
    Number,
    /// Any text.
    Text,
    /// A file or a folder.
    Path,
    /// One of these words.
    Choice(&'static [&'static str]),
    /// Some of these words, with commas between them ([`list`]).
    List(&'static [&'static str]),
}

impl Kind {
    /// What a value may be, for the guide and for warnings: `0 or 1`,
    /// `a number`, `dark or light`.
    pub fn allowed(&self) -> String {
        match self {
            Kind::Flag => "1 (on) or 0 (off)".into(),
            Kind::Number => "a number".into(),
            Kind::Text => "text".into(),
            Kind::Path => "a path".into(),
            Kind::Choice(words) => words.join(", "),
            Kind::List(words) => format!("a list of: {}", words.join(", ")),
        }
    }
}

/// Who reads a variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The library, in every app.
    Library,
    /// The developer tools: the inspector, the profiler, logs.
    Tools,
    /// One platform or one renderer.
    Backend,
    /// The example apps of this repository (not the library).
    Apps,
    /// Tests, benchmarks and examples. No effect on an app's users.
    Tests,
    /// The build.
    Build,
}

impl Scope {
    pub const ALL: [Scope; 6] = [Scope::Library, Scope::Tools, Scope::Backend, Scope::Apps, Scope::Tests, Scope::Build];

    /// The heading of the scope in the guide.
    pub fn title(self) -> &'static str {
        match self {
            Scope::Library => "The library",
            Scope::Tools => "Developer tools and logs",
            Scope::Backend => "Platforms and renderers",
            Scope::Apps => "The example apps",
            Scope::Tests => "Tests, benchmarks and examples",
            Scope::Build => "The build",
        }
    }
}

/// One environment variable.
#[derive(Clone, Copy, Debug)]
pub struct Var {
    pub name: &'static str,
    pub kind: Kind,
    /// What holds when the variable is not set.
    pub default: &'static str,
    /// The API that does the same from code. It wins over the variable.
    pub api: &'static str,
    pub doc: &'static str,
    pub scope: Scope,
}

const fn var(scope: Scope, name: &'static str, kind: Kind, default: &'static str, api: &'static str, doc: &'static str) -> Var {
    Var { name, kind, default, api, doc, scope }
}

/// The API of the variables with no setting of their own.
const SET: &str = "`rf_util::env::set`";

use Kind::{Choice, Flag, List, Number, Path, Text};
use Scope::{Apps, Backend, Build, Library, Tests, Tools};

/// Every `RF_*` variable, sorted by scope and then by name.
pub const VARS: &[Var] = &[
    // ---- the library
    var(Library, "RF_ACCESSIBILITY", Flag, "on when a screen reader asks", "`rf_access::Options::force`", "`0` keeps the bridge to screen readers off. `1` starts it at once, also when no screen reader runs."),
    var(Library, "RF_ASSETS_DIR", Path, "not set", "`Ui::set_assets`", "A folder that asset files come from first, with hot reload. The shipped assets come after it. For editing an app's files while it runs."),
    var(Library, "RF_ATLAS_BUDGET_MB", Number, "the device profile's (64; 40 on a small device)", "`BuilderOptions::atlas_budget`", "The megabytes of GPU atlas pages of glyphs and paths before they are dropped and drawn again."),
    var(Library, "RF_BLUR_SIGMA", Number, "4", "`BuilderOptions::blur_sigma`", "The largest standard deviation in texels of one pass of a GPU blur (1 to 4). Less than 4 blurs a smaller picture: a little less smooth."),
    var(Library, "RF_COLOR_SCHEME", Choice(&["dark", "light"]), "the system's", "`Ui::set_preferred_color_scheme`", "The color scheme, whatever the system says: `@media (prefers-color-scheme)` follows it, and so do the example apps' skins."),
    var(Library, "RF_CPU_CACHE_MB", Number, "96", SET, "The most megabytes of clip masks that the CPU renderer keeps from one frame for the next."),
    var(Library, "RF_CPU_THREADS", Number, "one per CPU core", "`Renderer::with_options` (`cpu_threads`)", "The threads of the CPU renderer when the app asks for the default. `1` renders on the calling thread."),
    var(Library, "RF_DEVICE_PROFILE", Choice(&["low", "normal", "high"]), "from the memory of the device", "`BuilderOptions::profile`", "The device profile of the GPU renderers: the budgets for pictures, glyphs and kept layers, and on `low` 3D scenes without multisampling and animations at 60 frames a second. See docs/device-profiles.md."),
    var(Library, "RF_FRAME_CLOCK", Choice(&["timer", "early", "off"]), "the display's frame events", SET, "`timer`: a timer at the refresh rate in place of the display's events. `early`: frames start at the display's frame, never later. `off`: no pacing."),
    var(Library, "RF_GLASS_REDUCED", Flag, "the device profile's (0; 1 on a small device)", "`BuilderOptions::glass_reduced`", "`1`: the GPU renderers draw the glass material (`material: liquid-glass`) with less work: no dispersion and a smaller blur. `0`: the full glass, also on a small device."),
    var(Library, "RF_GPU_LINES", Flag, "1", "none", "`0`: strokes of paths that change every frame go through the sprite atlas instead of GPU line pieces (to compare)."),
    var(Library, "RF_LANG", Text, "the system's", "`Ui::set_locale` (`language`)", "The languages of the UI as if the system had them, best liked first: `de-AT,en`. The UI shows the language table that matches best."),
    var(Library, "RF_LAYER_BUDGET_MB", Number, "the device profile's (256; 48 on a small device)", "`BuilderOptions::layer_budget`", "The megabytes of GPU textures that kept layers may hold."),
    var(Library, "RF_LOCALE", Text, "the system's regional format", "`Ui::set_locale` (`format`)", "The locale of numbers and dates as if it were the system's regional format: `de-AT`."),
    var(Library, "RF_MAX_FPS", Number, "the display's rate", "`AppOptions::max_animation_fps`", "The most frames per second for animations (1 to 1000). Input still gets every display frame. On macOS it also caps the display's frame events."),
    var(Library, "RF_MODE", Choice(&["release", "debug", "editor"]), "debug in a debug build, else release", "`Ui::set_mode`", "The mode the UI starts in. Debug mode turns the developer tools on."),
    var(Library, "RF_PICTURE_BUDGET_MB", Number, "the device profile's (a part of the GPU's memory)", "`BuilderOptions::picture_budget`", "The megabytes of GPU atlas pages that pictures may take before the pages drawn least recently are used again."),
    var(Library, "RF_PICTURE_DENSITY", Number, "the screen's", "`BuilderOptions::picture_density`", "The most device pixels per logical pixel a large picture is kept at on the GPU (`2`: on a screen with 3, a photo has two thirds of its pixels and is stretched). Less memory, more GPU time. `0`: no limit."),
    var(Library, "RF_PLATFORM", Choice(&["auto", "headless", "wayland", "x11", "macos", "windows", "ios", "android", "web"]), "auto", "`Platform::headless`, `rf_app::run_on`", "The window system to use. `headless` opens no window: for tests and servers."),
    var(Library, "RF_PRESENT_MODE", Choice(&["low-latency", "vsync", "immediate"]), "vsync", "`AppOptions::present_mode`", "How frames go to the display."),
    var(Library, "RF_RENDERER", Choice(&["vulkan", "metal", "d3d12", "webgpu", "cpu"]), "the best one that works", "`Renderer::cpu`, `Renderer::new`", "The renderer of a window. `cpu` needs no GPU."),
    var(Library, "RF_RENDER_THREAD", Flag, "0", "`AppOptions::render_thread`", "Record and present on a render thread."),
    var(Library, "RF_SCALE", Number, "the screen's", "`Ui::update` with the scale of your choice", "The scale factor of windows on X11 (1, 1.5, 2)."),
    var(Library, "RF_SCENE_SAMPLES", Number, "the device profile's (4; 1 on a small device)", "`BuilderOptions::scene_samples`", "The most samples per pixel of a 3D scene on the GPU: `4`, or `1` for no multisampling."),
    var(Library, "RF_SCROLLBAR_JUMP", Flag, "the system's", "`Platform::inject_appearance`", "A click on a scroll bar track jumps to that place (`1`) or pages (`0`)."),
    var(Library, "RF_SMOOTH_WHEEL", Flag, "1", "`Ui::set_scroll_config` (`smooth_wheel`)", "`0`: a wheel notch jumps to its place at once. `1`: the view glides there."),
    var(Library, "RF_SUBPIXEL", Choice(&["unknown", "none", "rgb", "bgr", "vrgb", "vbgr"]), "the screen's", "`Ui::set_subpixel_order`", "The order of the color stripes of the screen, for LCD text. `none` gives gray text."),
    // ---- developer tools and logs
    var(Tools, "RF_AUDIO_LOG", Flag, "0", SET, "rf-audio prints what its devices and streams do."),
    var(Tools, "RF_GPU_BACKGROUND", Flag, "1", "`rf_render::gpu::Builder::set_background_clears`", "`0`: an opaque rectangle over the whole window is drawn, not taken as the clear color: the picture is the same (to compare)."),
    var(Tools, "RF_GPU_LAYER_PARTS", Flag, "1", "`rf_render::gpu::Builder::set_layer_parts`", "`0`: a layer much larger than the window, inside a transform, is drawn in full (up to 8192 pixels), not only the part that can show (to compare)."),
    var(Tools, "RF_GPU_MERGE_PASSES", Flag, "1", "`rf_render::gpu::Builder::set_merge_passes`", "`0`: under backdrop filters each cut of the page is a render pass of its own: the picture is the same (to compare)."),
    var(Tools, "RF_GPU_PICTURE_TILES", Flag, "1", "`rf_render::gpu::Builder::set_picture_tiles`", "`0`: a large picture is one tile as large as an atlas page, not small tiles in small pages: the picture is the same (to compare)."),
    var(Tools, "RF_GPU_RETAIN", Flag, "1", "`rf_render::gpu::Builder::set_keep`", "The GPU renderers keep the instances of the parts of a frame that did not change, and draw again only the pixels that changed. `0` builds and draws every frame in full: the picture is the same."),
    var(Tools, "RF_GPU_SHADOW_HOLES", Flag, "1", "`rf_render::gpu::Builder::set_shadow_holes`", "`0`: a shadow under its box is one quad over the whole box, not strips around it: the picture is the same (to compare)."),
    var(Tools, "RF_GPU_SHEETS", Flag, "1", "`rf_render::gpu::Builder::set_layer_sheets`", "`0`: every small effect layer has a texture and a render pass of its own, not a part of a shared sheet: the picture is the same (to compare)."),
    var(Tools, "RF_GPU_STRETCH_PICTURES", Flag, "1", "`rf_render::gpu::Builder::set_stretched_pictures`", "`0`: a small picture in a large box is scaled to the box on the CPU and kept that large, not kept small and stretched by the GPU (to compare)."),
    var(Tools, "RF_HTTP_CACHE", Flag, "1", "`rf_net::Client::cache`, `rf_http::Request::cache`", "`0`: the HTTP cache of the process keeps nothing, so every request goes to the server. It tells whether a wrong answer comes from the cache."),
    var(Tools, "RF_HTTP_REUSE", Flag, "1", "none", "`0`: every HTTP request makes a new connection and closes it, as before connections were kept (Linux, libcurl). To measure what kept connections save, and to tell whether a failure comes from a connection that was used again."),
    var(Tools, "RF_INSPECT", List(&["0", "1", "tcp", "open", "window", "panel", "no-panel", "remote", "lan", "connect"]), "on in debug and editor mode", "`rf_app::tools::Tools`, `rf_inspector::Options`", "The inspector and the inspection protocol. `0`: both off. `1`: both on, also in a release build that allows it. `tcp`: the protocol listens on TCP, not on a Unix socket. `open`: the panel is open at the start. `window` or `panel`: open, in its own window or in a panel of the app. `no-panel`: the protocol without the panel. `remote`: tools on another computer can attach with the pairing code the app shows, through a port forwarded over USB (the app listens on its own 127.0.0.1). `lan`: the same over the local network (the app listens on its Wi-Fi address; the traffic is not encrypted). `connect`: the app listens nowhere and dials the desktop tool at `RF_INSPECT_HOST` (`rf-inspect-ui --listen`), proving `RF_INSPECT_KEY`. All three only in a debug build, or in a build with rf-app's feature `remote-inspect`."),
    var(Tools, "RF_INSPECT_BIND", Text, "the address of the default route", "`rf_inspect::Remote::bind`", "With `RF_INSPECT=lan`: the address of this device that the remote listener binds (`192.168.1.20`). Never all addresses."),
    var(Tools, "RF_INSPECT_DIR", Path, "`$XDG_RUNTIME_DIR/renderfi-inspect`", "`rf_inspect::ServerOptions::dir`", "The folder where apps that can be inspected write their endpoint files."),
    var(Tools, "RF_INSPECT_HOST", Text, "not set", "`rf_inspect::Connect::host`", "With `RF_INSPECT=connect`: `host:port` of the desktop tool that the app dials, as `rf-inspect-ui --listen` prints it (`192.168.1.20:47816`; without a port 47816). Only an address of the device or of the local network."),
    var(Tools, "RF_INSPECT_KEY", Text, "not set", "`rf_inspect::Connect::key`", "With `RF_INSPECT=connect`: the key that `rf-inspect-ui --listen` printed (at least 16 characters). It is never sent: the app and the tool prove that they know it."),
    var(Tools, "RF_INSPECT_PORT", Number, "47815", "`rf_inspect::Remote::port`", "With `RF_INSPECT=remote` or `lan`: the TCP port of the remote listener."),
    var(Tools, "RF_LAYOUT_CHECKS", Flag, "1", SET, "The layout ends a change at the first node that keeps its size. `0` lays out every node above a change up to a box of a fixed size: the layout is the same."),
    var(Tools, "RF_MEMORY_LOG", Number, "off", "`Ui::set_memory_log`", "Print the memory use every so many seconds (`1` means every 5 seconds)."),
    var(Tools, "RF_PAINT_CULL", Flag, "1", "none", "`0`: nothing is left out of a display list for the clip around it: every node that is shown is in the list, in view or not. It tells whether a wrong picture comes from a node that was left out."),
    var(Tools, "RF_PAINT_FLAT", Flag, "0", SET, "Build every display list in one piece, with no kept pieces. It tells whether a wrong picture comes from a kept piece."),
    var(Tools, "RF_PAINT_MOVES", Flag, "1", "none", "A kept run of children that only scrolled by whole pixels is used again with an offset; the picture is the same. `0` records it again (to measure)."),
    var(Tools, "RF_PAINT_RUNS", Flag, "1", "none", "`0`: long child lists are not kept in runs of children in the display list (to measure)."),
    var(Tools, "RF_PART_REPORT", Flag, "0", "`Ui::set_part_reach_report`", "Report the rules of page and app sheets that reach the inner parts of built-in widgets (`body * { padding: 0 }` on the field of a date picker): once per rule, part and widget, in the log (source `css`) and in `Ui::rules_reaching_parts`."),
    var(Tools, "RF_PLATFORM_LOG", Flag, "0", SET, "rf-platform prints what the window system says."),
    var(Tools, "RF_PROFILE", Choice(&["0", "1", "open", "window", "panel"]), "0", "`rf_profiler::Options::background`", "The profiler records from the start. `open`, `window` and `panel` also show it."),
    var(Tools, "RF_RENDER_LOG", Flag, "0", SET, "The renderers print what they choose: the device, the swapchain, the present mode."),
    var(Tools, "RF_SHOW_DAMAGE", Flag, "0", SET, "The CPU renderer tints what it drew again in each frame."),
    var(Tools, "RF_SHOW_FPS", Flag, "0", SET, "Print the frames per second of each window once a second."),
    var(Tools, "RF_STARTUP_TRACE", Flag, "0", "`rf_trace::startup`", "Print where the time from the start of `main` to the first frame went."),
    var(Tools, "RF_TOOLS", Flag, "on with `RF_MODE=debug` or `editor`", "`rf_app::tools::install`", "`1` puts the developer tools into every app window with no code. `0` keeps them out."),
    var(Tools, "RF_TRACE_CLOCK", Choice(&["tsc", "instant"]), "tsc where the CPU has a steady one", SET, "The clock of trace records. `instant` uses the system clock."),
    // ---- platforms and renderers
    var(Backend, "RF_D3D12_DEBUG", Flag, "0", "`D3d12Options::debug`", "Direct3D 12: turn the debug layer on."),
    var(Backend, "RF_D3D12_SHADER_CACHE", Flag, "1", SET, "Direct3D 12: `0` does not keep compiled shaders on disk."),
    var(Backend, "RF_D3D12_WARP", Flag, "0", SET, "Direct3D 12: use the software device (WARP)."),
    var(Backend, "RF_METAL_FAST_MATH", Flag, "1", SET, "Metal: `0` compiles the shaders without fast math."),
    var(Backend, "RF_VULKAN_ALL_DRIVERS", Flag, "0", SET, "Vulkan: load every installed driver, also the ones for GPUs that are not in the machine."),
    var(Backend, "RF_VULKAN_VALIDATION", Flag, "0", "`VulkanOptions::validation`", "Vulkan: turn the validation layers on."),
    var(Backend, "RF_WIN32_FIBERS", Flag, "1", SET, "Windows: `0` runs the message loop on the app's stack. The app then does not draw during a resize."),
    // ---- the example apps
    var(Apps, "RF_SKIN", Choice(&["default", "harbor", "mono", "slate", "platform"]), "default", "`rf_widgets::skin::set`", "The showcase and the skins app: the widget skin."),
    var(Apps, "RF_SKIN_FILE", Path, "not set", "`rf_widgets::skin::set_file`", "The skins app: a skin from a CSS file. The file loads again when it changes."),
    var(Apps, "RF_STORE_DIR", Path, "`renderfi-store-sync` in the temporary folder", "none", "The store_sync example: the folder where it keeps its data."),
    var(Apps, "RF_SYSTEM_FONTS", Flag, "1 in the showcase, 0 in the skins app", "`Ui::enable_system_fonts`", "The showcase and the skins app: use the fonts of the system too (color emoji, other scripts)."),
    var(Apps, "RF_VERBOSE", Flag, "0", "none", "The modeler, the node graph and the terminal print what they do (the renderer, frame times)."),
    // ---- tests, benchmarks and examples
    var(Tests, "RF_ALL", Flag, "0", "none", "The template equivalence test of renderfi goes on after a failure and prints each reduced case."),
    var(Tests, "RF_AUTOCLOSE_MS", Number, "not set", "`rf_app::auto_close`", "Close the app after this many milliseconds. For checking a window with no person there. `rf_app::run` and `rfRun` read it."),
    var(Tests, "RF_BENCH_FULL", Flag, "0", "none", "The CPU benchmark runs every scene at every size."),
    var(Tests, "RF_BENCH_SECONDS", Number, "10", "none", "The profiler's open_bench example records this many seconds in the background before it opens the viewer."),
    var(Tests, "RF_BENCH_WAIT_MS", Number, "3", "none", "The wait of one frame in the profiler's open_bench example, in milliseconds."),
    var(Tests, "RF_BENCH_ZONES", Number, "300", "none", "The zones per frame of the app in the profiler's open_bench example."),
    var(Tests, "RF_BLESS", Flag, "0", "none", "Tests write their golden files new and do not compare. Look at the difference before you commit."),
    var(Tests, "RF_CASES", Number, "set by each test", "none", "How many random cases the random tests run."),
    var(Tests, "RF_COSTS", Text, "all pages", "none", "The frame cost measurement of rf-vulkan (frame_costs) runs only the pages named: `feed,glass`."),
    var(Tests, "RF_COSTS_COMPARE", Text, "now", "none", "The frame cost measurement of rf-vulkan measures these variants of the renderer in turns: `now,whole-shadows`. The test file lists them."),
    var(Tests, "RF_COSTS_OUT", Path, "not set", "none", "The frame cost measurement of rf-vulkan writes a picture of each page into this folder."),
    var(Tests, "RF_COSTS_ROUNDS", Number, "1", "none", "The frame cost measurement of rf-vulkan measures each variant this many times and prints its best time."),
    var(Tests, "RF_DRIVER_LOG", Flag, "0", "none", "The app driver of `rf_app::testing` prints why each loop turn happens."),
    var(Tests, "RF_DUMP", Flag, "0", "none", "The modeler example of renderfi prints its node tree."),
    var(Tests, "RF_FEED_SAMPLED", Flag, "0", "none", "The feed benchmark of renderfi (feed_bench) lets a sampler that is not its parent read its stacks (Linux: eu-stack -p)."),
    var(Tests, "RF_FEED_ZONES", Flag, "0", "none", "The feed benchmark of renderfi (feed_bench) prints every trace zone and the frame report of each case."),
    var(Tests, "RF_FRAMES", Text, "all", "none", "The guard against hidden work of renderfi looks at these kinds of frames alone: their numbers, with commas (`2,4`)."),
    var(Tests, "RF_FULL", Flag, "0", "none", "The template equivalence test of renderfi also prints the failing case as it was before the reduction."),
    var(Tests, "RF_FUZZ_DUMP", Flag, "0", "none", "The document fuzz test of renderfi prints the document of each case."),
    var(Tests, "RF_GPU_KEEP", Flag, "0", "none", "The GPU tests keep their pictures, also when they pass."),
    var(Tests, "RF_GUIDE_SYNC", Flag, "0", "none", "The guide tests write the code blocks of the guide pages new from the examples (and this page's tables from the variable table)."),
    var(Tests, "RF_HW_TRACE", Flag, "0", "none", "The guard against hidden work of renderfi prints the numbers of each frame it draws."),
    var(Tests, "RF_INSPECTOR_SHOTS", Path, "not set", "none", "The inspector binding tests write the panel and the app as PNG files into this folder."),
    var(Tests, "RF_INTERACT_ALLOCS", Flag, "0", "none", "The interaction benchmark of renderfi prints the allocations per frame of each part of the frame."),
    var(Tests, "RF_INTERACT_COUNT", Number, "2000", "none", "The interaction benchmark of renderfi: how many items its long list has."),
    var(Tests, "RF_INTERACT_FRAMES", Number, "120", "none", "The interaction benchmark of renderfi: how many frames each case runs."),
    var(Tests, "RF_INTERACT_PLAIN", Flag, "0", "none", "The interaction benchmark of renderfi uses only core nodes: no select and no slider."),
    var(Tests, "RF_INTERACT_ZONES", Flag, "0", "none", "The interaction benchmark of renderfi prints the trace zones of a frame."),
    var(Tests, "RF_KNOWN", Flag, "0", "none", "The random UI test of renderfi also uses the values of bugs it found before."),
    var(Tests, "RF_LATENCY_MS", Number, "3000", "none", "The latency benchmark of rf-app: how long it runs."),
    var(Tests, "RF_LATENCY_SCENE", Text, "anim", "none", "The latency benchmark of rf-app: the scene."),
    var(Tests, "RF_LIST_FRAMES", Number, "400", "none", "The list benchmark of renderfi (list_bench): how many frames each case runs."),
    var(Tests, "RF_LIST_ROWS", Number, "1000", "none", "The list benchmark of renderfi (list_bench): how many rows the list has."),
    var(Tests, "RF_LOAD_NODES", Number, "2000", "none", "The load benchmark of renderfi: how many nodes."),
    var(Tests, "RF_LOAD_REPS", Number, "9", "none", "The load benchmark of renderfi: how many runs."),
    var(Tests, "RF_LOAD_TRACE", Flag, "0", "none", "The load benchmark of renderfi and the thumbnails example record a trace."),
    var(Tests, "RF_NET_TEST_URL", Text, "a public HTTP/2 server", "none", "The internet test of rf-net (`reuse.rs`, ignored by default) loads this https URL to check TLS and HTTP/2."),
    var(Tests, "RF_ONLY", Number, "not set", "none", "The random UI test of renderfi runs only the case with this number."),
    var(Tests, "RF_PAGE_DARK", Flag, "0", "none", "With RF_PAGE_PNG: the picture is in the dark color scheme."),
    var(Tests, "RF_PAGE_DUMP", Flag, "0", "none", "The web-parity app's page test prints the tree of the page."),
    var(Tests, "RF_PAGE_PNG", Text, "not set", "none", "The web-parity app's page test writes the picture of the whole page at the phone's width to this PNG file."),
    var(Tests, "RF_POINTER_LOCK", Flag, "0", "none", "The window example of rf-platform locks the pointer."),
    var(Tests, "RF_PROBE", Text, "not set", "none", "The web probe test of renderfi runs only the probes whose file name has this text, and prints what it found."),
    var(Tests, "RF_PROBE_PNG", Text, "not set", "none", "With RF_PROBE: the web probe test also writes the picture of each probe it runs to this PNG file."),
    var(Tests, "RF_RECORD", Path, "not set", "`rf_testkit::Recorder`", "rf-testkit writes the steps of a test to this file."),
    var(Tests, "RF_REDUCE", Flag, "1", "none", "`0`: the guard against hidden work of renderfi prints a failing page as it is, not the smallest page that still fails."),
    var(Tests, "RF_SCALE_ALLOCS", Flag, "0", "none", "The scale benchmark of renderfi counts the callers of each allocation (slow)."),
    var(Tests, "RF_SCALE_DENSITY", Number, "3", "none", "The scale benchmark of renderfi: device pixels per CSS pixel."),
    var(Tests, "RF_SCALE_DOC", Flag, "0", "none", "The scale benchmark of renderfi: the document scrolls, not a box in it."),
    var(Tests, "RF_SCALE_FRAMES", Number, "480", "none", "The scale benchmark of renderfi: how many frames of flinging each length runs."),
    var(Tests, "RF_SCALE_N", Text, "10,50,100,200,400", "none", "The scale benchmark of renderfi: the numbers of cards, with commas."),
    var(Tests, "RF_SCALE_PAGE", Path, "not set", "none", "The scale benchmark of renderfi flings this page instead of its own."),
    var(Tests, "RF_SCALE_TOUCH", Flag, "0", "none", "The scale benchmark of renderfi changes a class on one node in every frame."),
    var(Tests, "RF_SCALE_ZONES", Flag, "0", "none", "The scale benchmark of renderfi prints the trace zones per frame."),
    var(Tests, "RF_SECONDS", Number, "900", "none", "The random UI test of renderfi stops after this many seconds."),
    var(Tests, "RF_SEED", Number, "set by each test", "none", "The seed of the random tests. A failing test prints the seed to run again."),
    var(Tests, "RF_SHOT_DIR", Path, "not set", "none", "The modeler's GPU picture tests write their GPU and CPU pictures into this folder."),
    var(Tests, "RF_STEPS", Number, "12", "none", "The template equivalence test of renderfi: how many steps each random case has."),
    var(Tests, "RF_TREE_PNG", Flag, "0", "none", "The tree picture tests of rf-widgets write their pictures as PNG files."),
    var(Tests, "RF_VIDEO_TEST_SOURCE", Text, "not set", "none", "The GStreamer test of rf-video decodes this file or URL and prints what it found."),
    var(Tests, "RF_VT_FRAMES", Flag, "0", "none", "The showcase view transition test writes its frames as PNG files to out/view-transition."),
    var(Tests, "RF_WEB_ALLOCS", Flag, "0", "none", "The web page benchmark of renderfi counts the callers of each allocation, per case (slow)."),
    var(Tests, "RF_WEB_CSS", Text, "not set", "none", "The web page benchmark of renderfi adds these rules at the end of the sheet, to try what a rule costs."),
    var(Tests, "RF_WEB_FEED", Number, "40", "none", "The web page benchmark of renderfi: how many rows the repeat has."),
    var(Tests, "RF_WEB_FRAMES", Number, "120", "none", "The web page benchmark of renderfi: how many frames each case runs."),
    var(Tests, "RF_WEB_PLAIN", Flag, "0", "none", "The web page benchmark of renderfi uses inline styles without var(), to see what var() costs."),
    var(Tests, "RF_WEB_ROWS", Number, "150", "none", "The web page benchmark of renderfi: how many rows the table has."),
    var(Tests, "RF_WEB_SHAPES", Flag, "0", "none", "The web page benchmark of renderfi adds page rules for the shapes inside the svg icons."),
    var(Tests, "RF_WEB_WARNINGS", Flag, "0", "none", "The web page benchmark of renderfi prints up to 100 warnings of the page."),
    var(Tests, "RF_WEB_ZONES", Flag, "0", "none", "The web page benchmark of renderfi prints the time of each trace zone per frame."),
    var(Tests, "RF_WPT_DUMP", Flag, "0", "none", "The web platform tests of renderfi print the node tree of each page."),
    var(Tests, "RF_WPT_ONLY", Text, "not set", "none", "The web platform tests of renderfi run only the pages whose path has one of these words (commas between them)."),
    var(Tests, "RF_WPT_VERBOSE", Flag, "0", "none", "The web platform tests of renderfi print every failing check."),
    var(Tests, "RF_WPT_WRITE", Flag, "0", "none", "The web platform tests of renderfi write the file of expected failures new. Look at the difference first."),
    // ---- the build
    var(Build, "RF_BUILD_VERBOSE", Flag, "0", "none", "The build script of fatmap-sys prints the compiler commands."),
    var(Build, "RF_CHECK_ONLY", Flag, "0", "none", "The build script of fatmap-sys compiles no C++ (for `cargo check` and clippy on machines with no C++ compiler)."),
];

/// The table entry of a variable.
pub fn find(name: &str) -> Option<&'static Var> {
    VARS.iter().find(|v| v.name == name)
}

// ---- reading ----------------------------------------------------------------

static HAS_OVERRIDES: AtomicBool = AtomicBool::new(false);
static OVERRIDES: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// Give a variable a value for this process (`None`: take the value
/// away again, so that the real environment counts). This is the API
/// twin of the variables with no setting of their own. Call it before
/// the code that reads the variable runs: many variables are read once.
pub fn set(name: &str, value: Option<&str>) {
    check_name(name);
    let mut all = OVERRIDES.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|(n, _)| n != name);
    if let Some(v) = value {
        all.push((name.to_string(), v.to_string()));
    }
    HAS_OVERRIDES.store(!all.is_empty(), Ordering::Release);
}

/// A name with the library's prefix must be in the table (debug builds).
#[inline]
fn check_name(name: &str) {
    debug_assert!(!name.starts_with("RF_") || find(name).is_some(), "the environment variable {name} is not in the table of rf_util::env: add it there (and to docs/guide/environment.md)");
}

/// The value of a variable as it is written: from [`set`], else from the
/// environment. `None` when it is not set or is not Unicode.
pub fn raw(name: &str) -> Option<String> {
    check_name(name);
    if HAS_OVERRIDES.load(Ordering::Acquire) {
        let all = OVERRIDES.read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, v)) = all.iter().find(|(n, _)| n == name) {
            return Some(v.clone());
        }
    }
    std::env::var(name).ok()
}

/// Is the variable set at all (to any value, also an empty one)?
pub fn is_set(name: &str) -> bool {
    raw(name).is_some()
}

/// The value without spaces around it. `None` when the variable is not
/// set or is empty.
pub fn text(name: &str) -> Option<String> {
    let v = raw(name)?;
    let t = v.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// On or off from a word: `1`, `true`, `yes`, `on` or `0`, `false`,
/// `no`, `off`. Letter case does not count.
pub fn parse_flag(value: &str) -> Option<bool> {
    let v = value.trim();
    let is = |words: &[&str]| words.iter().any(|w| v.eq_ignore_ascii_case(w));
    if is(&["1", "true", "yes", "on"]) {
        Some(true)
    } else if is(&["0", "false", "no", "off"]) {
        Some(false)
    } else {
        None
    }
}

/// A flag: `Some(true)` for `1`, `true`, `yes`, `on`; `Some(false)` for
/// `0`, `false`, `no`, `off`; `None` when the variable is not set or
/// empty. Any other value gives a warning and `None`.
pub fn flag(name: &str) -> Option<bool> {
    let v = text(name)?;
    let on = parse_flag(&v);
    if on.is_none() {
        warn(name, &v, "use 1 (or true, yes, on) or 0 (or false, no, off)");
    }
    on
}

/// Is the flag on? Not set counts as off.
pub fn on(name: &str) -> bool {
    flag(name) == Some(true)
}

/// A number. A value that is not a number gives a warning and `None`.
pub fn number<T: FromStr>(name: &str) -> Option<T> {
    let v = text(name)?;
    let n = v.parse::<T>().ok();
    if n.is_none() {
        warn(name, &v, "use a number");
    }
    n
}

/// The words of a list, in lower case. Commas and spaces part the
/// words. Empty when the variable is not set.
pub fn list(name: &str) -> Vec<String> {
    let words: Vec<String> = text(name).map(|v| v.split([',', ' ']).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect()).unwrap_or_default();
    if let Some(Var { kind: Kind::List(known), .. }) = find(name) {
        for w in words.iter().filter(|w| !known.contains(&w.as_str())) {
            warn(name, w, &format!("the words are: {}", known.join(", ")));
        }
    }
    words
}

/// A value read by `parse` (a word of a set: `vsync`, `dark`). When
/// `parse` does not know the value there is a warning and `None`.
pub fn parsed<T>(name: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let v = text(name)?;
    let out = parse(&v);
    if out.is_none() {
        let allowed = find(name).map(|var| var.kind.allowed()).unwrap_or_default();
        warn(name, &v, &format!("use one of: {allowed}"));
    }
    out
}

/// The word of a variable whose table entry is a set of words
/// ([`Kind::Choice`]): the value in lower case when it is one of them.
/// Any other value gives a warning and `None`.
pub fn choice(name: &str) -> Option<&'static str> {
    let Some(Var { kind: Kind::Choice(words), .. }) = find(name) else {
        debug_assert!(false, "{name} is not a variable with a set of words");
        return None;
    };
    parsed(name, |v| words.iter().copied().find(|w| v.eq_ignore_ascii_case(w)))
}

/// One warning per variable and value, on stderr and in the log.
#[cold]
fn warn(name: &str, value: &str, fix: &str) {
    static SEEN: RwLock<Vec<String>> = RwLock::new(Vec::new());
    let key = format!("{name}={value}");
    let mut seen = SEEN.write().unwrap_or_else(|e| e.into_inner());
    if seen.contains(&key) {
        return;
    }
    seen.push(key);
    drop(seen);
    let line = format!("the environment variable {name} has the value '{value}', which is not valid: {fix}. The variable is ignored (see docs/guide/environment.md)");
    eprintln!("renderfi: {line}");
    crate::log_warn!("env", "{line}");
}

// ---- the guide page ------------------------------------------------------------

/// The tables of `docs/guide/environment.md`: one per scope, one row per
/// variable.
pub fn guide_tables() -> String {
    let mut out = String::new();
    for scope in Scope::ALL {
        out.push_str(&format!("### {}\n\n| Variable | Values | Default | API | What it does |\n|---|---|---|---|---|\n", scope.title()));
        for v in VARS.iter().filter(|v| v.scope == scope) {
            let values = match v.kind {
                Kind::Flag => "`1` or `0`".to_string(),
                Kind::Number => "a number".to_string(),
                Kind::Text => "text".to_string(),
                Kind::Path => "a path".to_string(),
                Kind::Choice(words) => words.iter().map(|w| format!("`{w}`")).collect::<Vec<_>>().join(", "),
                Kind::List(words) => format!("a list of {}", words.iter().map(|w| format!("`{w}`")).collect::<Vec<_>>().join(", ")),
            };
            out.push_str(&format!("| `{}` | {} | {} | {} | {} |\n", v.name, values, v.default, v.api, v.doc));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_complete() {
        let mut last = (0usize, "");
        for v in VARS {
            let scope = Scope::ALL.iter().position(|s| *s == v.scope).unwrap();
            assert!((scope, v.name) > last, "{} is out of order or there twice", v.name);
            last = (scope, v.name);
            assert!(v.name.starts_with("RF_") && v.name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'), "{}", v.name);
            assert!(!v.doc.is_empty() && !v.default.is_empty() && !v.api.is_empty(), "{} needs a text, a default and an API", v.name);
            assert!(v.doc.ends_with('.') || v.doc.ends_with(')'), "{}: the text ends with a full stop", v.name);
        }
    }

    #[test]
    fn one_parser() {
        for (value, want) in [("1", Some(true)), ("true", Some(true)), ("ON", Some(true)), ("yes", Some(true)), ("0", Some(false)), ("off", Some(false)), ("No", Some(false)), ("False", Some(false)), ("2", None), ("maybe", None)] {
            assert_eq!(parse_flag(value), want, "{value}");
        }
        // (each test has its own variable: the overrides are for the whole process)
        set("RF_SHOW_FPS", Some(" on "));
        assert!(on("RF_SHOW_FPS"));
        set("RF_SHOW_FPS", Some(""));
        assert_eq!(flag("RF_SHOW_FPS"), None);
        set("RF_SHOW_FPS", Some("sometimes"));
        assert_eq!(flag("RF_SHOW_FPS"), None, "a wrong word is ignored, with a warning");
        set("RF_SHOW_FPS", None);

        set("RF_CPU_CACHE_MB", Some("32"));
        assert_eq!(number::<usize>("RF_CPU_CACHE_MB"), Some(32));
        set("RF_CPU_CACHE_MB", Some("many"));
        assert_eq!(number::<usize>("RF_CPU_CACHE_MB"), None);
        set("RF_CPU_CACHE_MB", None);

        set("RF_INSPECT", Some("Window, tcp"));
        assert_eq!(list("RF_INSPECT"), ["window", "tcp"]);
        set("RF_INSPECT", None);

        set("RF_COLOR_SCHEME", Some("Dark"));
        let scheme = |v: &str| ["dark", "light"].into_iter().find(|w| v.eq_ignore_ascii_case(w));
        assert_eq!(parsed("RF_COLOR_SCHEME", scheme), Some("dark"));
        set("RF_COLOR_SCHEME", Some("blue"));
        assert_eq!(parsed("RF_COLOR_SCHEME", scheme), None);
        set("RF_COLOR_SCHEME", None);
    }

    /// The root of the repository.
    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// `docs/guide/environment.md` has the tables of this module between
    /// its two marks. `RF_GUIDE_SYNC=1` writes them new.
    #[test]
    fn the_guide_page_matches_the_table() {
        const BEGIN: &str = "<!-- the tables below are made from rf_util::env::VARS; RF_GUIDE_SYNC=1 cargo test -p rf-util writes them new -->\n";
        const END: &str = "<!-- end of the tables -->";
        let path = root().join("docs/guide/environment.md");
        let page = std::fs::read_to_string(&path).expect("docs/guide/environment.md");
        let (start, end) = (page.find(BEGIN).expect("the begin mark") + BEGIN.len(), page.find(END).expect("the end mark"));
        let want = format!("\n{}", guide_tables());
        if page[start..end] != want {
            if on("RF_GUIDE_SYNC") {
                std::fs::write(&path, format!("{}{}{}", &page[..start], want, &page[end..])).unwrap();
            } else {
                panic!("docs/guide/environment.md does not match rf_util::env::VARS. Run: RF_GUIDE_SYNC=1 cargo test -p rf-util");
            }
        }
    }

    /// Every `RF_*` name that Rust code of the repository reads is in the
    /// table, and code reads the environment only through this module.
    #[test]
    fn code_reads_only_variables_of_the_table() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                let name = e.file_name();
                if p.is_dir() {
                    if !matches!(name.to_str(), Some("target" | "third_party" | ".git" | "out")) {
                        walk(&p, out);
                    }
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        for top in ["crates", "apps", "examples", "tools", "bench"] {
            walk(&root().join(top), &mut files);
        }
        assert!(files.len() > 100, "the source files were not found");
        let mut problems = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            let shown = f.strip_prefix(root()).unwrap_or(&f).display().to_string();
            // (this file, build scripts and rf-gen's text are not readers)
            if shown.ends_with("rf-util/src/env.rs") || shown.ends_with("build.rs") {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                // a direct read of an RF_ variable
                for call in ["env::var(\"RF_", "env::var_os(\"RF_"] {
                    if line.contains(call) {
                        problems.push(format!("{shown}:{}: reads the environment directly; use rf_util::env", i + 1));
                    }
                }
                // a read through this module
                let mut rest = line;
                while let Some(at) = rest.find("env::") {
                    rest = &rest[at + 5..];
                    let Some(open) = rest.find('(') else { break };
                    if !matches!(&rest[..open], "flag" | "on" | "number" | "text" | "list" | "parsed" | "raw" | "is_set" | "set") && !rest[..open].starts_with("number::<") {
                        continue;
                    }
                    let arg = &rest[open + 1..];
                    if let Some(name) = arg.strip_prefix("\"RF_") {
                        let name = format!("RF_{}", &name[..name.find('"').unwrap_or(0)]);
                        if find(&name).is_none() {
                            problems.push(format!("{shown}:{}: {name} is not in the table of rf_util::env", i + 1));
                        }
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
