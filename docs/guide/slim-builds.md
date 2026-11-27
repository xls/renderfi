# Slim builds: pick the parts of the engine

renderfi is split into crates, and each crate has Cargo features for its
optional parts. The default features turn **everything** on, so the
examples and a new app get it all. An app that wants a smaller program turns
the defaults off (`default-features = false`) and lists the parts it uses.
Features only add: a part is either in the program or not, and a part that
is off costs nothing (its code is not in the binary).

Code that uses a part that is off still compiles where that is possible,
and degrades in a clear way:

- `rf_app::ToolHost` is there without the `tools` feature; every call does
  nothing. The app's loop is the same with and without the tools.
- Markup that uses a widget of a group that is off gets an error that names
  the feature: `unknown element <tree-view>: this widget needs the
  rf-widgets feature 'tree-view', which this build leaves out`.
- Without `bidi` all text is laid out left to right; without `color-emoji`
  colour fonts draw in the text colour; without `system-fonts` only the
  app's fonts are used.
- The C library exports every function in every build. A function of a part
  that is off returns `RF_ERROR_FEATURE_NOT_PRESENT`, and `rfGetFeatures`
  says what is in.

## Sizes

Release builds with the `dist` profile (`cargo build --profile dist`: LTO,
one codegen unit, no symbols), Linux x86-64. "Resident" is the peak memory
of the app when it shows its first frames on the headless platform (CPU
renderer) and quits. `scripts/check_features.sh size` makes this table.

| build | what is in | binary | resident |
|---|---|---|---|
| hello | core only: `default-fonts`, PNG; rf-app without tools | 5.9 MB | 12 MB |
| game HUD | core only: `default-fonts`, `animations`, PNG; rf-app without tools; its own native widget | 5.9 MB | 53 MB |
| slim | core with `default-fonts`, PNG and JPEG; rf-widgets `basic`; rf-app without tools | 6.3 MB | 16 MB |
| full | the modeler: every feature, every widget, the tools | 11.0 MB | 125 MB |

The C library: `librenderfi_c.so` is 11.2 MB with every feature and
7.0 MB with `--no-default-features --features default-fonts,animations`.

Every build has a window and the GPU renderer (rf-app, Vulkan here). The
game HUD keeps a render target the size of its window for its scene, which
is most of its memory. The bundled fonts (Noto Sans, about 1.8 MB) are a
large part of the smallest builds: an app that brings its own fonts turns
off `default-fonts` too. A build without rf-app's `tools` has none of the
profiler, inspector, editor or protocol code: `nm` on a release build of
the game HUD finds no symbol of those crates.

## The web

A web build is downloaded before it starts, so its size counts more. The
numbers and a slim preset for `wasm32-unknown-unknown` are in
[docs/platforms/web.md](../platforms/web.md) (section "Size"): 1.9 MB (0.7 MB gzipped)
for a hello world that loads its font from the page, 3.7 MB with the
bundled fonts, 4.6 MB for the showcase. The web build never has the CPU
renderer (fatmap), the developer tools or the screen reader bridge.

## The features

### renderfi (the core)

| feature | what it gives |
|---|---|
| `default-fonts` | the bundled Noto Sans fonts, so text works with no setup |
| `bidi` | right-to-left and mixed text (UAX #9) and Arabic joining forms; without it text is left to right |
| `color-emoji` | colour glyphs (COLR, CBDT, sbix, SVG fonts); without it colour fonts draw in one colour |
| `system-fonts` | the fonts installed on the system, for fallback and `font-family` names |
| `components` | markup components: `<component>`, `<link rel="component">`, `load_components` |
| `sandbox` | documents that are not trusted: `load_document` and its policies |
| `html-preset` | the HTML preset: `div`, `p`, `ul` and friends as elements |
| `inspect` | source positions of nodes and rules for the inspector and the layout editor |
| `accessibility` | the accessibility tree for screen readers (`accessibility_tree`) |
| `animations` | CSS `transition` and `animation`; without them style changes jump |
| `images` | all image decoders below |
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
| `node-graph` | the `node-graph` editor |
| `skins` | the built-in skins (harbor, mono, slate) and skin switching (needs `basic`) |

The shared pieces (the CSS-variable helpers of `skin`, the row pooling of
`reuse.rs`, the tree helpers) are built when a group needs them. Scroll bars
are in the core (`renderfi::scrollbar`), so every group and your own native
widgets use the same ones.

### rf-app, rf-image, rf-text, rf-access

| crate | feature | what it gives |
|---|---|---|
| rf-app | `tools` | the profiler, the inspector, the layout editor, the inspection protocol (`ToolHost`) and the frame rate line (`RF_SHOW_FPS`) |
| rf-app | `accessibility` | the screen reader bridge of the OS (rf-access); without it `accessibility()` gives a bridge that does nothing |
| rf-image | one per decoder | as renderfi's image features (renderfi forwards them) |
| rf-text | `bidi`, `color-emoji`, `system-fonts` | as renderfi's (renderfi forwards them) |
| rf-access | `bridge` | the OS bridge itself |

### rf-capi (the C library)

The C library has the same names: `widgets`, `code-editor`, `lsp`, `tools`,
`accessibility`, `sandbox`, `components`, and renderfi's features. A slim
`librenderfi_c`:

```sh
cargo build --profile dist -p rf-capi --no-default-features --features default-fonts,animations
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

**Full** (the default: everything):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi" }
rf-widgets = { path = "../renderfi/crates/rf-widgets" }
rf-app = { path = "../renderfi/crates/rf-app" }
```

**Slim** (forms and dialogs, no developer tools, PNG and JPEG):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi", default-features = false, features = ["default-fonts", "jpeg"] }
rf-widgets = { path = "../renderfi/crates/rf-widgets", default-features = false, features = ["basic"] }
rf-app = { path = "../renderfi/crates/rf-app", default-features = false }
```

**Game** (CSS, images and your own widgets; no rf-widgets, no tools):

```toml
[dependencies]
renderfi = { path = "../renderfi/crates/renderfi", default-features = false, features = ["default-fonts", "animations"] }
rf-app = { path = "../renderfi/crates/rf-app", default-features = false }
rf-platform = { path = "../renderfi/crates/rf-platform" }
```

Turn a part on again by adding its feature: a slim app with the tree view
is `features = ["basic", "tree-view"]`; a game that wants its tools in
debug builds can list `rf-app/tools` behind a feature of its own.

Features are unified per build: when two crates of one build ask for the
same crate with different features, it gets all of them. Build a slim app
by itself (`cargo build -p my-app`), not with the whole workspace, to see
its real size.

## The game HUD example

`examples/game_hud` is a HUD on core renderfi alone, in a clean tactical
look: dark see-through panels with thin outlines, one accent colour and one
warning colour. It has shield and health bars with segments and a damage
"chip", ammo with magazine pips, an objective tracker, a compass strip, a
minimap, a kill feed that slides in and out, damage numbers that pop and
rise, a crosshair with a hit marker, red screen edges at low health, a
pause menu that works with the keyboard and an inventory grid with rarity
colours and a tooltip. All of it is markup and CSS (`hud.rfml`, `hud.css`)
sized in `rem`, with a root font size that follows the window, plus one
native widget of its own (a radial cooldown dial). When the system asks
for less motion, the HUD turns its animations off. It runs in the game's
own loop with a fixed tick, draws the game's scene first (a night sky over
a moving grid floor, through a render target) and the HUD on top, and
copies the game state into the HUD each frame. The C version
(`examples/c/game_hud.c`, `rfPollEvents`, `rfRenderWindow`) loads the same
markup and stylesheet and paints the same dial from C. The top of
`examples/game_hud/src/main.rs` says where bringing your own GPU device
(architecture review item 9) would make it better.

```sh
cargo run --release -p game-hud
cargo run --release -p game-hud -- --shots out/game_hud   # PNGs of four scenes, no window
scripts/build_c_example.sh game_hud
```

## Before a release

`scripts/check_features.sh` builds the important combinations with
`cargo check`: each crate with no default features, each feature alone,
the slim and the game presets, and everything. It is not part of
`cargo test`; run it before a release, and after a change that adds a
`cfg(feature = ...)`. `scripts/check_features.sh size` also makes the size
table above.
