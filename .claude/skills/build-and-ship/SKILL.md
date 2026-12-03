---
name: build-and-ship
description: Build a renderfi app for release on Linux (Wayland, X11), Windows (MSVC, clang-cl), macOS (an .app bundle, signing) and the web (wasm), with slim builds and size limits. Use when you make a release build, package an app, cut the binary size, or are asked about iOS or Android.
---

# Build and ship

One Rust program runs on every desktop system and, with `rf_app::run`, in a browser. The platform pages have the details and the checks by hand: `docs/platforms/linux.md`, `docs/platforms/windows.md`, `docs/platforms/macos.md`, `docs/platforms/web.md`.

## The CPU renderer is opt-in

A default build on every target (Linux, Windows, macOS, the web, the C
library) has only the GPU renderers: Vulkan, Direct3D 12, Metal, WebGPU.
The CPU renderer (fatmap, C code) is the Cargo feature `cpu-renderer` of
renderfi, rf-render, rf-app, rf-capi and the apps with a fallback
(`--features cpu-renderer`). Turn it on only when the release must also
run on machines without a working GPU (about 1 MB). Without it, a machine
with no usable GPU gets the error "no usable GPU, and this build has no
CPU renderer ...". The tests turn it on through their dev-dependencies.

fatmap is fetched once, for the tests and for builds with the feature:

```sh
sh scripts/bootstrap.sh        # fatmap (C). Once, and after third_party/fatmap.lock changes
```

```bat
scripts\bootstrap.cmd
```

A build with the feature needs a C compiler for fatmap. There are no
dependencies from crates.io.

## The profiles

| profile | command | use |
|---|---|---|
| `release` | `cargo build --release -p <app>` | daily work and tests |
| `dist` | `cargo build --profile dist -p <app>` | shipping: LTO, one codegen unit, no symbols. Panics still unwind |
| `slim` | `cargo build --profile slim -p <app>` | the smallest program: `dist` with `opt-level = "z"` and `panic = "abort"` |
| `web` | set by `scripts/build_web.sh` | the web: `dist` with `opt-level = "s"` |

## Linux (Wayland and X11)

```sh
cargo build --profile dist -p showcase       # the program is target/dist/showcase
```

- One binary serves Wayland and X11. `Platform::new` uses Wayland when `WAYLAND_DISPLAY` is set, else X11. `RF_PLATFORM=x11` forces one.
- The system libraries (libwayland-client, libxkbcommon, libX11, Vulkan, libcurl for HTTPS) are opened at run time. The program starts without them and says what is missing. So there is nothing to link against, and the list of packages to depend on is short.
- The renderer is Vulkan (a 1.3 driver); the CPU renderer is the fallback only with `cpu-renderer`.
- Ship the assets inside the binary: "Ship a single binary" in [assets.md](../../../docs/guide/assets.md#ship-a-single-binary).
- Packages (AppImage, Flatpak) are not scripted yet (`docs/ROADMAP.md`, part 4). A `.desktop` file needs the `app_id` of the window as its name, so the desktop finds the icon.

## Windows (MSVC, clang-cl)

1. Install Rust with the MSVC toolchain (`stable-x86_64-pc-windows-msvc`) and the "Desktop development with C++" part of Visual Studio or the Build Tools.
2. For fatmap (only with `cpu-renderer` and for the tests), add the Visual Studio component "C++ Clang Compiler for Windows". The build finds `clang-cl` by itself and prefers it: its code is faster. Without it the build uses `cl` and prints one line that says so.
3. Build:

```bat
scripts\bootstrap.cmd
cargo build --profile dist -p showcase
```

```powershell
scripts\bootstrap.ps1
cargo build --profile dist -p showcase
```

- The program is `target\dist\showcase.exe`. It needs no DLL of renderfi next to it.
- The renderer is Direct3D 12; the CPU renderer is the fallback only with `cpu-renderer`. The system libraries are opened at run time.
- `RF_BUILD_VERBOSE=1` prints the C compiler and its flags. "failed to run the C compiler" means that neither `clang-cl` nor `cl` was found.
- From Linux, type-check the Windows code with `scripts/check_windows.sh` (nothing is linked).
- Installers (MSI, MSIX) and code signing are not scripted yet.

## macOS (an .app bundle and signing)

```sh
sh scripts/bootstrap.sh
cargo build --profile dist -p showcase
```

- Needs macOS 11 or later and the Xcode command line tools. The renderer is Metal.
- The program runs as a bare binary: the backend makes it a normal app with a Dock icon and a menu bar. A bundle is needed to ship it, and for URL schemes and file types (`rf_services::register`).
- renderfi has no bundle script yet (`docs/ROADMAP.md`, part 4: packaging is "later"). Make the bundle by hand with the system's tools. These steps are the standard ones of macOS and were not run in this repository:

```text
MyApp.app/
  Contents/
    Info.plist            CFBundleExecutable, CFBundleIdentifier, CFBundleName, CFBundleVersion,
                          CFBundleIconFile, NSHighResolutionCapable = true
    MacOS/myapp           the program from target/dist
    Resources/myapp.icns  the icon

codesign --force --options runtime --sign "Developer ID Application: NAME" MyApp.app
xcrun notarytool submit MyApp.zip --keychain-profile PROFILE --wait
xcrun stapler staple MyApp.app
```

- For both CPU kinds build twice (`--target aarch64-apple-darwin`, `--target x86_64-apple-darwin`) and join the two programs with `lipo -create`.
- From Linux, type-check the macOS code with `scripts/check-apple.sh`.
- `scripts/sign_bundle.sh` is something else: it signs an `.rfb` asset bundle, so an app loads only assets that you signed (`docs/security.md`).

## The web (wasm)

```sh
scripts/build_web.sh showcase                 # writes out/web/showcase: index.html, renderfi.js, app.wasm
python3 scripts/serve_web.py out/web/showcase # serves it on this machine
scripts/test_web.sh web-hello                 # tests the build without a browser
scripts/check_web.sh                          # type-check only
```

- The target is `wasm32-unknown-unknown`. `scripts/web_env.sh` says where the scripts look for the toolchain.
- The window is a canvas of the page, the renderer is WebGPU. WebGPU needs a secure page: `localhost` or https.
- An app for the web cannot own its loop: use `rf_app::run`. The example is `examples/web_hello/src/main.rs`. Read "One loop for native windows and the web" in [app-loop.md](../../../docs/guide/app-loop.md#one-loop-for-native-windows-and-the-web-rf_apprun).
- `wasm-opt -Oz` runs when it is installed.
- An agent does not open a browser to check the build. `scripts/test_web.sh` runs the app with a host of the test.

## Slim builds and size limits

A program holds only the parts it uses. Each crate has Cargo features: fonts, image formats, widget groups, the tools, the CPU renderer. Read [slim-builds.md](../../../docs/guide/slim-builds.md).

```sh
cargo build --profile slim -p slim-builds     # the slim example: examples/slim
scripts/check_features.sh size                # every feature combination, then the size table
```

| build | what is in | size (Linux x86-64) |
|---|---|---|
| hello | the core, one font, PNG and JPEG, the GPU renderer only | about 5.6 MB |
| slim | the core, PNG and JPEG, the basic widgets | about 6.1 MB |
| full | the modeler: every feature, every widget, the tools | about 13 MB |

- `scripts/check_features.sh size` fails when hello, slim or the game HUD is over its limit. The limits are at the top of the script. When a change grows a slim build, find out why with `scripts/bloat.py` before you raise a limit. Code with one copy per type costs the most: sort with `rf_util::sort` (one copy of the code in the program) unless the sort has many items and runs in every frame.
- Leave the developer tools out of a release: rf-app without its `tools` feature, or `RF_TOOLS=0`.
- The `slim` profile uses `panic = "abort"`: a panic ends the program, and the C library cannot turn it into an error code.
- A new feature of renderfi must not grow the slim builds: put it behind a Cargo feature (the skill `contribute-to-renderfi`).

## iOS and iPadOS

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
scripts/build_ios.sh showcase --sim --run             # a simulator, booted without a window
scripts/build_ios.sh showcase --device --run --log    # the connected device; --log shows what the app prints
```

- `scripts/build_ios.sh` builds the package, makes `out/ios/<sim|device>/<bin>.app` with its Info.plist (the scene manifest, a launch screen, 120 Hz, the Files app folder), signs it (the simulator ad hoc; a device with the best development profile of Xcode's folders and its certificate, or `RF_IOS_PROFILE` and `RF_IOS_SIGN`) and installs and starts it. `--plist extra.plist` adds keys (usage texts, URL schemes, `UIBackgroundModes`).
- Device signing: when no profile fits the bundle id, the device and the capabilities, the script signs automatically. It writes a small Xcode project (`out/ios/signing/<bundle id>/`, automatic signing, the app's entitlements) and runs `xcodebuild -allowProvisioningUpdates -allowProvisioningDeviceRegistration`, which registers the device and downloads a fitting profile. The user needs once: an Apple account in Xcode > Settings > Accounts, Developer Mode on the device, the device paired. `RF_IOS_TEAM` picks the team, `--no-auto-sign` (or `RF_IOS_AUTO_SIGN=0`) stops with what the closest profiles lack, `--auto-sign` forces a new profile. Not run on a Mac yet; `scripts/tests/build_ios_signing.sh` tests it with fake tools (docs/platforms/ios.md, "Signing for a device").
- The app's icon: `RF_IOS_ICON=icon-1024.png` (1024 x 1024, no alpha channel). `actool` compiles it as an asset catalog with the one 1024 icon (`Assets.car` and the `CFBundleIcons` keys); without `actool`, `sips` makes the home screen PNGs. An icon with an alpha channel gets a warning; `RF_IOS_ICON_BACKGROUND=#ffffff` puts it on white. No variable: the system's default icon.
- Apps made with `rf_app::run` run as they are. An app with a loop of its own wraps its main code in `rf_platform::launch(app_main)`: UIKit must start first.
- One window per app (the scene's); renderfi draws menus and pickers inside it. The renderer is Metal; the CPU renderer only with `cpu-renderer`.
- The details, what is not done and the checks by hand: `docs/platforms/ios.md`. An agent runs the simulator only through `simctl` (never the Simulator app) and shuts down what it booted.

## Android

```sh
rustup target add aarch64-linux-android
scripts/build_android.sh showcase --sim --run               # the emulator: the running one, else the AVD in a window
scripts/build_android.sh showcase --sim --run --headless    # agents and CI: the emulator without a window
scripts/build_android.sh showcase --device --run --log      # the phone over adb; --log shows logcat
```

- On Windows run `scripts\build_android.cmd` or `scripts\build_android.ps1`: same options and variables (the SDK's Windows tools; Python 3 and a JDK are needed).
- `scripts/build_android.sh` builds the package as `lib<bin>.so`, makes `out/android/<bin>.apk` (the manifest, the Java activity of `crates/rf-platform/android` compiled with `javac` and `d8`, no Gradle), signs it with the debug key, and installs and starts it. `RF_*` variables reach the app through the system property `debug.renderfi.env`.
- The app's icon: `RF_ANDROID_RES=res` (Android Studio's res folder: `mipmap-*/ic_launcher.png`, `ic_launcher_round.png`, the adaptive icon in `mipmap-anydpi-v26`, `values/ic_launcher_background.xml`; the manifest gets `android:icon` and, when there is one, `android:roundIcon`) or `RF_ANDROID_ICON=icon.png` (one square PNG of at least 192 pixels, scaled to the five mipmap sizes by rf-image's `png_icon` example). Not both. No variable: the system's default icon.
- Every app runs as it is: rf-platform runs the program's `main` on a thread of its own. One window per app; renderfi draws menus and pickers inside it. The renderer is Vulkan; the CPU renderer only with `cpu-renderer`.
- `scripts/check_android.sh clippy` type-checks and lints the Android code on any machine.
- The details, what is not done and the checks by hand: `docs/platforms/android.md`. An agent starts the emulator only with `--headless`, never uses one the user has open, and stops only the one it started (`adb -s emulator-5584 emu kill`).

## Before you ship

- Run the checks of the skill `contribute-to-renderfi` when you changed renderfi itself.
- Ship no remote inspection: the feature `remote-inspect` of rf-app is for builds that go to a test phone. `cargo tree -p showcase -e features,no-dev -i rf-inspect | grep remote` (with the package of your app) must print nothing for the build you ship ([inspecting.md](../../../docs/guide/inspecting.md#remote-devices)).
- Start the release build once with `RF_PLATFORM=headless` and `RF_AUTOCLOSE_MS=2000`: it must start and end with no error and no window.
- The user tests the real window on each system. The lists of checks by hand are in the platform pages.
