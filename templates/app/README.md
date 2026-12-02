# my-app: a renderfi app in a repository of its own

A small app to start from: a window, markup and CSS in files, a markup
component, a native widget that follows CSS, the app's actions, and
headless tests. It builds on its own, outside the renderfi workspace.

| file | what it is |
|---|---|
| `src/main.rs` | the window and its loop (`rf_app::run`, `AppWindow`) |
| `src/lib.rs` | the UI (`ui()`) and what the actions do (`action`) |
| `src/dial.rs` | `<dial>`: a native widget that follows CSS, skin variables, states, motion, right to left and screen readers |
| `assets/ui.rfml` | the page |
| `assets/components.rfml` | `<setting-card>`: a markup component with props, a slot, scoped style, parts and an action |
| `assets/ui.css` | the theme (dark and light) and the rules |
| `tests/app.rs` | headless tests: the checklist of native widgets, CSS, input, motion, pictures |

## Start a new app from it

1. Copy this folder to a new repository.
2. In `Cargo.toml`, give the package its name, and replace each `path`
   dependency with the `git` line above it (`{ git = "https://github.com/xls/renderfi" }`).
   Pin a commit with `rev = "..."` when you want builds that repeat.
3. Rename `my_app` in `src/main.rs` and `tests/app.rs` to the new name.
4. `cargo run --release` opens the window. `cargo test --release` runs the
   tests with no window.

## Run it on every system

The same code runs everywhere: `rf_app::run` starts the app the way each
system wants (UIKit on iOS, the activity on Android, the page on the web).
renderfi's scripts build it; run them from this folder (they use the
project of the folder they run in, and write to `out/`):

| system | command, from this folder |
|---|---|
| Linux, Windows, macOS | `cargo run --release` |
| the web | `<renderfi>/scripts/build_web.sh my-app` (see docs/platforms/web.md) |
| iOS, simulator | `<renderfi>/scripts/build_ios.sh my-app --sim --run` (on a Mac with Xcode) |
| iOS, device | `<renderfi>/scripts/build_ios.sh my-app --device --run` |
| Android, emulator | `<renderfi>/scripts/build_android.sh my-app --sim --run` |
| Android, phone | `<renderfi>/scripts/build_android.sh my-app --device --run` |

`<renderfi>` is a clone of renderfi. Each system's page in `docs/platforms`
says what to install (Xcode and the Rust targets for iOS; the Android SDK,
the NDK and a JDK for Android). On a phone the window fills the screen
(`fullscreen` in `src/main.rs`).

The tests draw pictures with the CPU renderer. It needs `third_party/fatmap`
in renderfi (`sh scripts/bootstrap.sh` there). A `git` dependency does not
have it: for the picture tests, use a local clone of renderfi with path
dependencies (or `[patch]` the git ones to it).

## Read next

- [Start your own app in its own repository](../../docs/guide/howto-own-app-repository.md)
- [Make a CSS-aware native widget](../../docs/guide/howto-css-aware-native-widget.md)
- [Make a reusable component in markup](../../docs/guide/howto-markup-component.md)
- [The guide](../../docs/guide/README.md)
