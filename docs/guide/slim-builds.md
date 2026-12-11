# Slim builds: pick the parts of the engine

renderfi is split into crates, and each crate has Cargo features for its
optional parts. The default features turn **everything but the CPU
renderer** on, so the examples and a new app get it all and draw with the
GPU. An app that wants a smaller program turns the defaults off
(`default-features = false`) and lists the parts it uses.

**The CPU renderer is opt-in** on every target (Linux, Windows, macOS and
the C library; the web never has it). A default build draws with the GPU
only: Vulkan, Direct3D 12, Metal or WebGPU. Turn it on with the feature
`cpu-renderer` (renderfi, rf-render, rf-app, rf-capi, and the apps that
have a fallback, for example `cargo run -p modeler --features
cpu-renderer`). Tests that compare CPU pictures get it through their
dev-dependencies: rf-testkit turns it on by default, and a crate whose
tests draw by themselves names it (`renderfi = { path = ..., features =
["cpu-renderer"] }` under `[dev-dependencies]`). `scripts/bootstrap.sh`,
which fetches fatmap, is only needed for this feature and for the tests.
Features only add: a part is either in the program or not, and a part that
is off costs nothing (its code is not in the binary).

Code that uses a part that is off still compiles where that is possible,
and degrades in a clear way:

- `rf_app::tools::install` is there without the `tools` feature; it does
  nothing. The app is the same with and without the tools.
- Markup that uses a widget of a group that is off gets an error that names
  the feature: `unknown element <tree-view>: this widget needs the
  rf-widgets feature 'tree-view', which this build leaves out`.
- Without `bidi` all text is laid out left to right; without `color-emoji`
  colour fonts draw in the text colour; without `system-fonts` only the
  app's fonts are used.
- Without `cpu-renderer` (the CPU renderer, fatmap; off by default) a
  window draws with the GPU only. When no GPU renderer can start, rf-app
  says so on stderr ("no usable GPU, and this build has no CPU renderer
  ...") and each frame fails with that error. `RF_RENDERER=cpu` gives the
  same error. The inspector's screenshots (`Page.captureScreenshot`) fail
  with a message that names the feature. `Ui::render`, `render_to_png` and the CPU 3D
  renderer (`Soft3d`) are not there; SVG colour glyphs are not drawn, as
  on the web. Layered colour glyphs (COLR, as Segoe UI Emoji on Windows)
  are drawn in Rust.
- Without `font-sans-bold` bold text is the regular face made bold by
  drawing (as browsers do); without `font-mono` mono text uses the sans
  face. With no bundled font, `system-fonts` gives the installed
  `sans-serif` and `monospace` faces.
- The C library exports every function in every build. A function of a part
  that is off returns `RF_ERROR_FEATURE_NOT_PRESENT`, and `rfGetFeatures`
  says what is in. The script bindings register only the functions of the
  parts that are in (see "Feature tags for bindings" below).

## Sizes

Linux x86-64, 2026-12-03. The small builds use the `slim` profile
(`cargo build --profile slim`: LTO, one codegen unit, no symbols,
`opt-level = "z"`, `panic = "abort"`), the modeler and the full C library
the `dist` profile. "Resident" is the peak memory of the app in its first
two seconds on the headless platform. `scripts/check_features.sh size`
(Windows: `scripts\check_features.cmd size`) makes this table, and fails
when hello, slim or the game HUD grows over its limit.

| build | what is in | binary (MiB) | resident (MiB) |
|---|---|---|---|
| hello | core only: `font-sans`, PNG and JPEG (it shares its package with slim); rf-app without tools, GPU renderer only | 5.35 | 8 |
| game HUD | core only: `font-sans`, `animations`, PNG; rf-app without tools, GPU renderer only; its own native widget; rf-audio for its sound (feature `sound`); built without its tuning panel (feature `tuning`, rf-widgets) | 5.37 | 9 |
| slim | core with `font-sans`, PNG and JPEG; rf-widgets `basic`; rf-app without tools, GPU renderer only | 5.77 | 15 |
| full | the modeler: every default feature (no CPU renderer), every widget, the tools (`dist`) | 17.37 | 30 |

The C library: `librenderfi_c.so` is 22.8 MB with the default features
(`dist`; every feature but the CPU renderer, which adds about 1 MB) and
8.4 MB with `--no-default-features --features font-sans,animations`
(`slim`; 2026-11-30. Before that, rf-app-kit turned on all of renderfi's
default features in every build of the C library.)

On 2026-11-30 the standard CSS of painting (several mask layers,
`clip-path` with `path()`, `shape()` and boxes, `border-image`,
`mask-border`, `background-attachment`, `background-blend-mode`,
`image-set()`, `cross-fade()` and gradient color spaces), `::first-line`,
`::first-letter`, `text-decoration-skip-ink`, scroll-driven animations and
`animation-composition` made the small builds about 0.15 MB larger
(hello 4.86 MB, after the CPU renderer became opt-in). They are part of CSS, so they stay in the core; a page
that does not use them pays no time for them. Motion paths are the Cargo
feature `motion-path`, and SVG filter graphs (`filter: url(#id)`, about
0.13 MB) the feature `svg-filters`.

The small builds grew by about 0.4 MB on 2026-11-29 (hello from 4.09 MB).
Most of it is signals (about 0.18 MB: the state by name and expressions in
markup), which belong in the smallest build: `<text>Hello {name}</text>`
and `set_data` are how even hello world shows its state. The rest is
motion between states (`@starting-style`, exit motion) and small parts of
the other new features. Observers and virtual lists, which a minimal app
does not need, are the features `observers` and `virtual-lists` (about
0.08 MB together with their unwinding tables), and view transitions are
part of `animations`.

They grew by about 0.1 MB more on 2026-11-30 with the CSS of the first
parity wave: the color spaces (`lab()`, `lch()`, `oklch()`, `color()`,
relative colors, `color-mix()`), the math functions of CSS Values 4, the
new units, the cascade keywords and counters. These are standard CSS that
any page may use, so they stay in the core; the limits went up with them.

About 0.15 MB more came on 2026-11-30 with the layout of the second CSS
wave (hello from 4.86 MB to 5.00 MB): `display:
contents`, `flow-root` and `list-item` with markers, `subgrid`, column
breaks, overflow per axis, `field-sizing`, inline boxes of spans, the
paint order of positioned nodes, writing modes and the logical
properties, and anchor positioning. They are standard CSS that any page
may use, so they stay in the core; the limits went up with them.

About 0.15 MB more (155 KB: hello from 5,273,752 to 5,429,032 bytes, slim
from 5,704,464 to 5,859,472, the game HUD from 5,307,256 to 5,462,280) came
on 2026-11-30 with the fourth CSS wave: the SVG paint properties (`fill`,
`stroke` and the others, with pictures made again for their values),
`transform-box`, the `::-webkit-scrollbar` parts, the text longhands of CSS
Text 4 (`text-wrap-*`, `white-space-collapse`, `text-align-last`,
`line-break`, `text-box`), the GSUB lookups for every OpenType feature and
the `font-variant-*`, `font-synthesis` and `font-optical-sizing`
properties, generated content (`quotes`, pictures in `content`,
`@counter-style`), the at-rules and selectors (`@import` with conditions,
`@custom-media`, `@scope` limits, `:open`, `:state()`,
`::details-content`, `dynamic-range`), the value functions (`attr()` with
types, `if()`, `sibling-index()`, `progress()`, `contrast-color()`) and
cards that break across columns. They are standard CSS that any page may
use, so they stay in the core; the limits of hello and slim went up with
them. The English hyphenation patterns of `hyphens: auto` (32 KB) are the
Cargo feature `hyphenation` (on by default; the small builds leave it out).

About 20 KB more (hello 5,481,200 bytes, slim 5,912,080, the game HUD
5,513,696) came on 2026-11-30 with the fifth CSS wave: page rules for the
shapes inside SVG pictures, `attr()` and `sibling-index()` inside
shorthands, the `media()` and `supports()` conditions of `if()`, the
conditions of `@import` on every at-rule of the file, and the sizes of
inline `<svg>` from CSS. They are standard CSS, so they stay in the core;
the limits went up with them (hello 5,500,000, slim 5,930,000, the game
HUD 5,535,000 bytes).

About 20 KB more (hello 5,517,408 bytes, slim 5,949,104, the game HUD
5,550,256) on 2026-12-01: the COLR colour glyphs (layers, gradients,
blend modes) are drawn in Rust without the CPU renderer, so emoji of a
COLR font (Segoe UI Emoji on Windows) show in every native GPU build.

About 60 KB more (hello 5,620,064 bytes, slim 6,054,848, the game HUD
5,652,112) later on 2026-12-01 with the layout parity fixes that a React
port found: flex and grid spans in text, inline-level boxes in lines,
logical and physical properties in one cascade, white space along the
flow, border widths on device pixels, fractional text heights, and
`align-self` and `justify-self` on absolute boxes and blocks. They are
standard CSS, so they stay in the core; the limits went up with them
(hello 5,660,000, slim 6,095,000, the game HUD 5,690,000 bytes).

About 30 KB more (hello 5,689,328 bytes, slim 6,124,224, the game HUD
5,710,288) the same day: page CSS on the shapes of an inline SVG (with
their transitions and keyframes), every HTML element in the HTML preset,
pictures that a CSS `url()` names loading on their own (SVG files drawn
as vectors), and math in `clip-path` shapes. The limits went up with them
(hello 5,720,000, slim 6,155,000, the game HUD 5,740,000 bytes).

About 40 KB more (hello 5,759,136 bytes, slim 6,194,800, the game HUD
5,781,776) later the same day, from more layout parity fixes: math in
mask, background and number properties, bound attributes inside an
inline SVG, scroll offsets that follow the content, baselines of empty
items, and paint order through nodes without a box. The limits went up
with them (hello 5,800,000, slim 6,235,000, the game HUD 5,820,000 bytes).

The small builds got smaller on 2026-12-03, with the limits as they were.
They had grown by about 270 KB since the last limits (hello to 6,027,688
bytes, slim to 6,467,056, the game HUD to 6,050,216): layout and style
parity fixes, the work per frame that follows what changed, the layers of
positioned boxes, the management of pictures on the GPU, and the form
hooks of the platforms. All of it is what a page or a port needs, so none
of it moved behind a feature. Two changes of the build took out 417 KB:

| change | saves in each small build |
|---|---|
| the Vulkan shaders are packed in the program (`crates/rf-vulkan/build.rs` packs the SPIR-V with deflate, 318 KB become 91 KB; a shader is unpacked when its module is made) | 226 KB |
| one sort for the sorts that are small or seldom (`rf_util::sort`): the standard library compiles its sort again for every type and closure, about 3.5 KB per call, 205 KB in hello | 191 KB |

Now hello has 5,610,168 bytes, slim 6,050,688 and the game HUD 5,633,496.
In code that is new, sort with `rf_util::sort::sort`, `sort_by` or
`sort_by_key` (stable, one copy of the code in the program) unless the
sort has many items and runs in every frame.

The headless platform has no GPU, so the builds without the CPU renderer
draw no pixels there: their resident memory is without a frame buffer.

Where the bytes of the slim build went (from 7.53 MB with the `dist`
profile, the CPU renderer and the three fonts, before these features
existed):

| change | saves |
|---|---|
| no CPU renderer (fatmap and rf-render's CPU code) | 0.6 MB |
| one bundled font instead of three | 1.2 MB |
| the `slim` profile: `panic = "abort"` | 0.5 MB |
| the `slim` profile: `opt-level = "z"` (`"s"` is 0.3 MB larger) | 1.3 MB |

What is left in the slim build (4.19 MB): about 2.3 MB of code (renderfi
0.47 MB, the Rust standard library with its hash maps and sorting 0.5 MB,
the window backends 0.15 MB, PNG and JPEG 0.15 MB, the widgets 0.12 MB,
SVG 0.1 MB), the Noto Sans font (0.6 MB), the Vulkan shaders (0.25 MB),
unwinding tables (0.4 MB, which Rust keeps for backtraces also with
`panic = "abort"`) and the backtrace printer of the standard library
(about 0.15 MB, which a stable Rust cannot leave out). Code generic over
many types (hash maps, sorting, drop code) is about 10% of the code and
spread thinly: no single generic function has more than 40 KB in all its
copies. `-C relocation-model=static` in `RUSTFLAGS` saves another 0.16 MB
(no position independent code).

Every build has a window and the GPU renderer (rf-app, Vulkan here). The
game HUD keeps a render target the size of its window for its scene. A
build without rf-app's `tools` has none of the profiler, inspector, editor
or protocol code: `nm` on a release build of the game HUD finds no symbol
of those crates. A build with the CPU renderer links only the parts of
fatmap it calls (fatmap is compiled with one section per function): a UI
that does not draw 3D on the CPU has none of fatmap's 3D code but the 3D
kernels its dispatch tables name (about 0.15 MB).

## The web

A web build is downloaded before it starts, so its size counts more. The
numbers and a slim preset for `wasm32-unknown-unknown` are in
[docs/platforms/web.md](../platforms/web.md) (section "Size"): 1.9 MB (0.7 MB gzipped)
for a hello world that loads its font from the page, 3.8 MB with the
bundled fonts, 4.8 MB for the showcase. The web build never has the CPU
renderer (fatmap), the developer tools or the screen reader bridge.

## The features

### renderfi (the core)

| feature | what it gives |
|---|---|
| `cpu-renderer` | **off by default.** The CPU renderer (fatmap, C code): the fallback when no GPU works, `RF_RENDERER=cpu`, `Ui::render`, `render_to_png`, `render_into`, the CPU 3D renderer. Without it fatmap is not built or linked. Never on the web |
| `default-fonts` | the three bundled Noto Sans fonts (about 1.8 MB), so text works with no setup: `font-sans`, `font-sans-bold` and `font-mono` |
| `font-sans` | Noto Sans Regular (0.6 MB), for all sans text; without `font-sans-bold` bold is made by drawing |
| `font-sans-bold` | Noto Sans Bold (0.6 MB) |
| `font-mono` | Noto Sans Mono (0.6 MB); without it mono text uses the sans face |
| `bidi` | right-to-left and mixed text (UAX #9) and Arabic joining forms; without it text is left to right |
| `color-emoji` | colour glyphs (COLR, CBDT, sbix, SVG fonts); without it colour fonts draw in one colour |
| `system-fonts` | the fonts installed on the system, for fallback and `font-family` names |
| `components` | markup components: `<component>`, `<link rel="component">`, `load_components` |
| `sandbox` | documents that are not trusted: `load_document` and its policies |
| `html-preset` | the HTML preset: `div`, `p`, `ul` and friends as elements, and its forms, links, details and dialogs with their input code (`:valid`, `pattern`, submit) |
| `contenteditable` | rich text editing in place: `contenteditable`, `Ui::text_edit`, the Selection API of editable content ([rich-text.md](rich-text.md)); without it `contenteditable` does nothing |
| `observers` | resize and intersection observers ([observers.md](observers.md)): `Ui::create_observer`, `on-resize`, `on-intersect`, `in-view`, `content-width`, `content-height`, and `loading="lazy"` images. Without it `create_observer` fails with an error that names the feature, the markup properties do nothing and lazy images load at once. The C library always has it |
| `virtual-lists` | virtual lists ([virtual-lists.md](virtual-lists.md)): a `<repeat>` with `item-size`, `estimate-size` or `virtual` builds only the rows in view. Without it such a repeat builds every row, and `scroll_to_index` and `virtual_range` find no virtual repeat. The C library always has it |
| `inspect` | source positions of nodes and rules for the inspector and the layout editor, and the part report (`set_part_reach_report`, `RF_PART_REPORT`); without it the part report stays off |
| `accessibility` | the accessibility tree for screen readers (`accessibility_tree`) and their requests (`Input::Access`); without it a request does nothing |
| `animations` | CSS `transition` and `animation`, and view transitions; without them style changes jump, and `start_view_transition` makes its change with no motion |
| `motion-path` | CSS motion paths: `offset-path`, `offset-distance`, `offset-rotate`, `offset-anchor` and `offset-position` ([Motion path](css.md#motion-path)); without it they give a warning and nothing moves along a path. The C library always has it |
| `svg-filters` | SVG filters on nodes: `filter: url(#id)` and `backdrop-filter: url(#id)` ([Effects](css.md#effects)): the filter graphs on the CPU and the GPU, their shader, and the reading of `<filter>` elements (about 0.13 MB). Without it a `url()` filter is left out of the list and the node is drawn without it. The filter functions (`blur()`, `drop-shadow()` ...) are always in |
| `liquid-glass` | the glass material: `material: liquid-glass` and the `glass-*` properties ([Liquid glass](css.md#liquid-glass)), used by the Liquid Glass skin of rf-widgets. Without it `material: liquid-glass` gives a warning and the node is drawn without the glass. The glass code of the GPU shader stays in |
| `images` | all image decoders below |
| `intl` | locale formatting like JavaScript's `Intl` (rf-intl): `formatNumber`, `formatDate`, `relativeTime`, `plural`, `formatList` in expressions and the plural rules of language tables, in English. Without it the functions write plain numbers and dates ([locale-formatting.md](locale-formatting.md)) |
| `intl-locales` | `intl` with the tables of 34 locales (about 360 KB of text) |
| `jpeg`, `webp`, `gif`, `tiff`, `bmp`, `ico`, `tga`, `qoi`, `psd`, `hdr`, `dds` | one image decoder each (PNG is always in); animated images play for the decoders that are in |

`renderfi::has_feature("bidi")` tells what a build has.

### rf-widgets (the widget groups)

| feature | what it gives |
|---|---|
| `basic` | the `Widgets` router, popups and tooltips, and the form widgets: `button`, text fields, `select`, menus, `checkbox`, `toggle`, `radio`, `slider`, `number-field`, `combo-box`, `tabs`, `toolbar`, dialogs, toasts, `progress`, `accordion`, `breadcrumbs`, search and password fields, the time ruler |
| `tree-view` | the `tree-view` outliner (needs `basic`) |
| `data-grid` | the `data-grid` table (needs `basic` and `pickers`) |
| `property-grid` | the `property-grid` inspector (needs `basic` and `pickers`) |
| `dock` | docking: splits, tab groups, panels |
| `pickers` | the date, time and colour pickers (needs `basic`) |
| `code-editor` | the `code-editor` (pulls in rf-syntax) |
| `skins` | the built-in skins (harbor, mono, slate, tokyo, liquid-glass) and skin switching (needs `basic`) |
| `autofill` | off by default: desktop autofill, the kept values of fields with `autocomplete` in a list under the field (pulls in rf-services' store; [autofill.md](autofill.md)) |

The shared pieces (the CSS-variable helpers of `skin`, the row pooling of
`reuse.rs`, the tree helpers) are built when a group needs them. Scroll bars
are in the core (`renderfi::scrollbar`), so every group and your own native
widgets use the same ones.

### rf-app, rf-image, rf-text, rf-access

| crate | feature | what it gives |
|---|---|---|
| rf-app | `cpu-renderer` | off by default: the CPU renderer as the fallback of windows (renderfi's `cpu-renderer`), and the inspector's screenshots |
| rf-app | `tools` | the profiler, the inspector, the layout editor, the inspection protocol (`rf_app::tools`) and the frame rate line (`RF_SHOW_FPS`) |
| rf-app | `remote-inspect` | off by default: the remote listener of the inspection protocol in a **release** build, for an app on a test phone ([inspecting.md](inspecting.md#remote-devices)). A debug build has it without the feature; a release build without it has no such code. Never turn it on for what you ship |
| rf-app | `accessibility` | the screen reader bridge of the OS (rf-access); without it `accessibility()` gives a bridge that does nothing |
| rf-image | one per decoder | as renderfi's image features (renderfi forwards them) |
| rf-text | `bidi`, `color-emoji`, `system-fonts` | as renderfi's (renderfi forwards them) |
| rf-render | `cpu-renderer` | as renderfi's (renderfi forwards it); off by default |
| rf-testkit | `cpu-renderer` | on by default: screenshots and golden pictures. Without it (`default-features = false`) the driver, the locators, text goldens and the input recorder stay, and the crate builds for the web |
| rf-inspect | `cpu-renderer` | the pictures of the inspection protocol (rf-app's `cpu-renderer` turns it on) |
| rf-inspect | `remote` | off by default: the remote listener and its pairing code in a release build (rf-app's `remote-inspect` turns it on) |
| rf-access | `bridge` | the OS bridge itself |
| rf-store | `ui`, `widgets`, `charts`, `sqlite` | views for `<repeat>` lists, the data grid and the tree view, chart series; the SQLite backend (opened at run time). All are defaults; with none, rf-store needs only rf-core |

### rf-capi (the C library)

The C library has the same names: `cpu-renderer` (off by default: add
`--features cpu-renderer`), `widgets`,
`code-editor`, `lsp`, `tools`, `remote-inspect` (off by default), `accessibility`, `sandbox`, `components`,
and renderfi's features, and `store` (the local database rf-store, the
`rfCreateStore` functions; see [data-store.md](data-store.md)). `code-editor` also has the glue between an editor and the editor help of script hosts (`rfCodeEditorAttachScript`, rf-complete), and `tools` has the checklist of native widgets (`rfCheckNativeWidgets`, rf-contract). Without `cpu-renderer`, `rfRenderToImage` returns
`RF_ERROR_FEATURE_NOT_PRESENT`, so does `rfCreateApp` with
`RF_RENDERER_PREFERENCE_CPU`, and `rfSetTargetScene` when no GPU draws the
window. A slim `librenderfi_c`:

```sh
cargo build --profile slim -p rf-capi --no-default-features --features font-sans,animations
```

```c
// from: examples/c/game_hud.c#c-features
    RfFeatureFlags features = 0;
    rfGetFeatures(&features);
    if (!(features & RF_FEATURE_WIDGETS_BIT)) {
        /* a slim library: rfEnableWidgets returns RF_ERROR_FEATURE_NOT_PRESENT */
        printf("built without rf-widgets: the HUD uses plain elements only\n");
    }
```

## Cargo.toml snippets

**Full** (the default: everything but the CPU renderer):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi" }
rf-widgets = { path = "../renderfi/crates/rf-widgets" }
rf-app = { path = "../renderfi/crates/rf-app" }
```

**Slim** (forms and dialogs, the GPU renderer only, no developer tools,
one font, PNG and JPEG):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi", default-features = false, features = ["font-sans", "jpeg"] }
rf-widgets = { path = "../renderfi/crates/rf-widgets", default-features = false, features = ["basic"] }
rf-app = { path = "../renderfi/crates/rf-app", default-features = false }
```

**Game** (CSS, images and your own widgets; the GPU renderer only; no
rf-widgets, no tools):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi", default-features = false, features = ["font-sans", "animations"] }
rf-app = { path = "../renderfi/crates/rf-app", default-features = false }
rf-platform = { path = "../renderfi/crates/rf-platform" }
```

Turn a part on again by adding its feature: a slim app with the tree view
is `features = ["basic", "tree-view"]`; a game that wants its tools in
debug builds can list `rf-app/tools` behind a feature of its own; an app
that must also run on machines without a working GPU adds
`rf-app/cpu-renderer` (about 1 MB).

Features are unified per build: when two crates of one build ask for the
same crate with different features, it gets all of them. Build a slim app
by itself (`cargo build -p my-app`), not with the whole workspace, to see
its real size.

## The game HUD example

`examples/game_hud` is a small game on core renderfi: a top-down arena
shooter with a HUD over it. It uses no developer tools, only renderfi,
rf-app and rf-platform, rf-audio for its sound (the Cargo feature
`sound`), and rf-widgets' `basic` group for the number fields of its
hidden tuning panel (the feature `tuning`, about 470 KB). Both features
are on by default, so the game and its web demo have them; the size table
above builds the game preset with `--no-default-features --features
sound`, so it stays core renderfi.

How to play:

| key | what it does |
|---|---|
| W A S D or the arrows | move |
| mouse | aim (the crosshair follows the pointer) |
| left button | fire; hold it for auto-fire |
| R | reload (the bar in the ammo panel shows the progress) |
| Q | overdrive, the crush shield: a ring around the ship grinds the enemies that touch it, pushes them back and stops their shots; no contact damage while it is on. It runs on a meter that fills with time and kills; Q again turns it off |
| E | pulse: hurts the enemies near you and pushes them back; cooldown 8 s |
| Space | dash: a quick dodge, nothing hits you while you dash; cooldown 2.5 s |
| 1 to 9, 0, the wheel | take a weapon in hand (when you have it) |
| M | sound on and off (the sound button in the HUD too) |
| N | the music off and on (on at first) |
| P | a hidden tuning panel (feature `tuning`): every weapon's numbers, the crush shield, each enemy's layers, shield regeneration, the spawn rate and the player's health, changed live while the game waits. Each is a number field: drag it to scrub (Shift: finer), click it to type a value, or Up and Down to pick a row and Left and Right to step it. The changed numbers, the volumes, mute and music are kept across runs in `tuning.json` in the system's settings folder (on Linux `$XDG_CONFIG_HOME/renderfi/game-hud/tuning.json`, else `~/.config/renderfi/game-hud/tuning.json`; on the web the page's local storage; `--tuning FILE` picks another file), written on Save, when the panel or the pause menu closes, and at exit; Reset to defaults writes the file at once; "Print to log" writes the numbers to stderr as text |
| Tab or I | inventory: the arrows select, Enter or a click uses an item or takes a weapon in hand |
| Escape | pause: Resume, Restart, the volumes of the effects and the music (Left and Right, or the minus and plus buttons; 0 to 100 %, kept over a restart; mute is apart), Quit (the arrows and Enter, or the mouse) |

Enemies come in waves from the edges of the arena. The first waves are
easy: drones (fast and weak), raiders and spitters (they keep away and
fire), with no shield or armor. Later waves bring brutes (one in each
third wave), splitters (they split into three fast mites), snipers (they
aim a while, a red line shows where, then fire a fast bolt), wisps
(quick, in a strong shield), chargers (they wind up and ram), bulwarks
(slow, in thick armor), zealots (with their shield gone and their health
low they light a fuse and charge), bloaters (rare, slow and glowing: they
only burst, so they are bombs to use in a crowd), carriers (huge,
with a shield and armor, they launch drones) and, from wave 6, linkers:
groups of 2 to 4 tied by glowing tethers, under one shield the group
shares. A group spreads out on an arc to fence you in; a tether that
crosses the ship zaps it, the crush shield cuts through a tether instead
(no zap, and the group's shield drains fast), and a dead linker breaks
its tethers and takes its share of the shield with it.

Kills give experience. Each new level fills the shield and unlocks the
next of ten weapons: the carbine, a scattergun, a ricochet launcher
(discs bounce off the walls), slow rockets (quick enemies sidestep them),
a 100-round LMG with a long reload, lure mines (enemies near a mine go to
it), a rail rifle, a wide beam that burns every enemy in its way to the
wall, a swarm pod (missiles that find their target) and an arc caster
(lightning that jumps from enemy to enemy). Each weapon has a range and
a damage falloff: full damage up to a start distance, then a straight line
down to a part of it at the range (the scattergun falls off fast, the rail
rifle and the ricochet discs not at all); rockets, missiles and mines lose
nothing over their flight, and their bursts are weaker toward the edge.

Enemies have layers: a shield (it comes back after a short time without
hits), armor (it does not come back and takes some damage off each hit)
and health. Each weapon does one kind of damage: kinetic (even on all
layers), armor-piercing (good on armor), energy (melts armor, weak on
shields) or blast (breaks shields, weak on armor). So a shielded wisp
calls for rockets or mines, a bulwark for the LMG or the beam. Damage
numbers take the colour of the layer hit, and each enemy shows a small
bar for each of its layers.

Some enemies (wisps, zealots, bloaters, carriers) have an energy core
that bursts a moment after they die. The burst hurts enemies and the
player alike, so one burst can set off the next: a chain, one link after
another, with a counter in the HUD and a score bonus. The crush shield
takes half of a burst's damage; a dash dodges it.

Enemies that touch you or hit you take the shield first, then health.
The shield charges again after a short pause in damage; health only comes
back with a medkit. Killed enemies drop pickups: ammo goes to the reserve;
medkits, shield cells and charge cells (all abilities ready and a full
meter at once) go to the inventory. Kills close together raise a combo
that multiplies the score. At no health the game is over; the game over
screen shows the score, the wave and the best score of this run of the
program.

The HUD shows the real state of the game: shield and health bars with
segments and a damage "chip"; a row of slanted weapon cards, one for each
slot (an empty frame for a weapon not found yet, a small card with its
code and rounds for one you have, a wide card with the name, the rounds,
the reserve and a magazine or reload bar for the one in hand; they change
size with a transition, and a new weapon's card lights up); the wave, the
level and its experience bar, the score, the combo and its timer, the
enemies left and the best score; a compass that follows the aim; a
minimap with every enemy, pickup (a mark of its own for each kind; it
blinks before it goes) and mine; a kill feed that slides in and out;
damage numbers at the enemies that pop and rise; a crosshair with a hit
marker; a banner at the start of each wave, a notice at each new level
and weapon, and a chain counter; red screen edges at low health; three
dials (the overdrive meter and two cooldowns; a key that cannot be used
yet is dim and shakes when pressed); a sound button; a pause menu, a game
over screen and an inventory grid with rarity colours and a tooltip. All of it is markup and CSS (`hud.rfml`, `hud.css`) sized
in `rem`, with a root font size that follows the window, plus one native
widget of its own (the radial cooldown dial; during overdrive it also
shows the time left). When the system asks for less motion, the HUD turns
its animations off.

The game runs in its own loop with a fixed tick of 1/60 s. Each frame it
draws the arena as one display list into a render target (rounded
rectangles only, so the GPU draws boxes and fills no paths), copies the
game state into the HUD (only the values that changed) and draws the
frame: the scene under the HUD. When the program ends it prints how long
its frames took on the CPU (`--demo` lets the game play itself, for a
busy screen). The sounds come from a small synthesizer in the manner of
the C64's SID chip (`sid.rs`: three voices a chip with triangle, saw,
pulse and noise, ADSR envelopes with the SID's rate table, ring
modulation, hard sync and a multimode filter), five chips on one rf-audio
output stream of the `Ambient` category ([audio.md](../audio.md)). Each
sound effect is a small program that sets a voice's registers a hundred
times a second (pitch sweeps, arpeggios, pulse width and filter sweeps);
the crush shield hums with a soft, low-passed pulse width drone that
fades in and out with it (the only loop; a tether makes a short crackle
when it forms and a zap when it hits, never a constant buzz). The music (`music.rs`) is two tracks of our own as
note data (one-bar patterns per voice and an order list, under 1 KB): a
heroic title track of about 39 seconds on the title screen, and a driving
battle track of 64 seconds in five kinds of section during play, a little
brighter and busier in later waves. A change of track waits for the end of
a bar, game over fades the music out, and N turns it off and on. The music
has a chip of its own, so it never takes the effects' voices. No sound
files; where there is no sound device the game is silent. `--shots DIR` (with `--features shots`: it needs the CPU
renderer) plays fourteen scripted scenes with a fixed seed and clock (a
fight, the crush shield, the inventory, the pause menu, game over,
rockets, the beam, mines, enemy layers, a new weapon, a chain of bursts,
tethered groups, the tuning panel, the title screen)
and saves pictures, with no window. The tests play the game headless with
a fixed seed: they move, shoot and kill, take damage, use the abilities
and every weapon, check the damage of each layer, the enemies' ways, the
chains, the HUD's cards and minimap, pick up items, use the menus and
restart; one plays six games to check that the first minute is easy and
that the game gets hard later.

The C version (`examples/c/game_hud.c`, `rfPollEvents`, `rfRenderWindow`)
loads the same markup and stylesheet and paints the same dial from C. It
is still the HUD over a scripted demo, not the game. The top of
`examples/game_hud/src/main.rs` says where bringing your own GPU device
(architecture review item 9) would make it better.

```sh
cargo run --release -p game-hud
cargo run --release -p game-hud --features shots -- --shots out/game_hud   # PNGs of fourteen scenes, no window
cargo run --release -p game-hud -- --demo                 # the game plays itself
scripts/build_c_example.sh game_hud                       # Windows: scripts\build_c_example.cmd game_hud
```

## The `slim` profile

`cargo build --profile slim` is the `dist` profile (LTO, one codegen
unit, no symbols) optimized for size, and with `panic = "abort"`:

```toml
[profile.slim]
inherits = "dist"
opt-level = "z"
panic = "abort"
```

What `panic = "abort"` changes: a panic ends the program at once. There
are no unwinding tables and no code to clean up while unwinding, which is
a large part of the savings. But a panic can no longer be caught: the C
library's functions return `RF_ERROR_INTERNAL` for a panic only when it
unwinds, so with this profile a bug in the library (or in a Rust callback)
ends the host program instead. A thread that panics also ends the whole
program, and `Drop` code does not run. Use `dist` when the program must
live through a panic (a plugin host, a long running service).

`opt-level = "z"` makes the smallest code; it is a little slower than
`"s"` or `3` in hot loops. The sizes of both are in the table above.

## Feature tags for bindings

Every function of the C API that belongs to an optional Cargo feature of
rf-capi has a `feature=` tag in `spec/renderfi.rfspec`
(`fn rfEnableWidgets ... feature=widgets`), and so does a struct that only
those functions use. rf-gen checks that each tag names a feature of
`crates/rf-capi/Cargo.toml` and has its bit in `RfFeatureFlags`, writes the
stubs that return `RF_ERROR_FEATURE_NOT_PRESENT`, and makes the AngelScript
registration ask `rfGetFeatures`: a script host registers only the
functions of the parts the library has (`rfas::Features::All` registers
all of them). See [scripting.md](scripting.md).

## Before a release

`scripts/check_features.sh` builds the important combinations with
`cargo check`: each crate with no default features, each feature alone,
the slim and the game presets, and everything. It is not part of
`cargo test`; run it before a release, and after a change that adds a
`cfg(feature = ...)`. `scripts/check_features.sh size` also makes the size
table above, and fails when hello, slim or the game HUD is over its size
limit (the limits are at the top of the script, a little above the sizes
in the table). On Windows the script is `scripts\check_features.cmd` (or
`.ps1`); it uses the same limits, which were set for the Linux builds.

`scripts/bloat.py BINARY` shows where the bytes of a program go: bytes
per crate, generic functions with the number of copies the compiler made
of each, and the biggest functions. Build with symbols for it:

```sh
CARGO_PROFILE_SLIM_STRIP=none cargo build --profile slim -p slim-builds
scripts/bloat.py target/slim/slim --top 30
```
