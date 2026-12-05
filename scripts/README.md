# Scripts

Each script that applies on Windows is here three times, with the same name,
the same arguments, the same output and the same exit code:

- `.sh` for Linux and macOS (and Git Bash),
- `.ps1` for PowerShell on Windows,
- `.cmd` for cmd.exe on Windows.

The comment at the top of each file says what the script does. The scripts
work from any folder.

```sh
scripts/build_c_example.sh window          # Linux, macOS
```

```bat
rem Windows, cmd.exe
scripts\build_c_example.cmd window
rem Windows, PowerShell
scripts\build_c_example.ps1 window
```

When PowerShell does not allow scripts ("running scripts is disabled on this
system"), use the `.cmd` file, or run the `.ps1` file for this one time with

```bat
powershell -ExecutionPolicy Bypass -File scripts\build_c_example.ps1 window
```

That changes no setting. The scripts need no administrator rights.

## The scripts and their twins

| Linux, macOS | PowerShell | cmd.exe | What it does |
|---|---|---|---|
| `bootstrap.sh` | `bootstrap.ps1` | `bootstrap.cmd` | Gets fatmap, the CPU renderer, at the commit of `third_party/fatmap.lock`. Only the tests and builds with the feature `cpu-renderer` need it. |
| `bootstrap_angelscript.sh` | `bootstrap_angelscript.ps1` | `bootstrap_angelscript.cmd` | Gets AngelScript for the example script host. |
| `build_angelscript_example.sh` | `build_angelscript_example.ps1` | `build_angelscript_example.cmd` | Builds the AngelScript example host and runs its test. `--no-test`, `--no-cargo`, `--no-fetch`. |
| `bootstrap_quickjs.sh` | `bootstrap_quickjs.ps1` | `bootstrap_quickjs.cmd` | Gets QuickJS (quickjs-ng, hash checked) for the JavaScript and TypeScript script host. |
| `build_quickjs_example.sh` | `build_quickjs_example.ps1` | `build_quickjs_example.cmd` | Builds the QuickJS script host and runs its test. |
| `build_plugin_example.sh` | `build_plugin_example.ps1` | `build_plugin_example.cmd` | Builds the example plugins static and dynamic (`examples/plugins`) and runs the example app both ways. `--no-test`, `--no-cargo`. |
| `build_c_example.sh` | `build_c_example.ps1` | `build_c_example.cmd` | Builds and runs a C example (`hello`, or the name you give). |
| `build_c_assets_example.sh` | `build_c_assets_example.ps1` | `build_c_assets_example.cmd` | Packs assets into a C array and builds the example that uses it. |
| `build_cpp_example.sh` | `build_cpp_example.ps1` | `build_cpp_example.cmd` | Builds and runs the C++ examples. |
| `build_web.sh` | `build_web.ps1` | `build_web.cmd` | Builds an app for the web into `out/web/<package>`. |
| `build_pages.sh` | `build_pages.ps1` | `build_pages.cmd` | Builds the website into `out/pages`: the landing page of `site/` and the web apps of `site/apps.txt` under `demos/`. GitHub Pages gets the same site. |
| `web_env.sh` | `web_env.ps1` | `web_env.cmd` | Finds the Rust toolchain for the web and sets `PATH`, `RUSTC` and `WEB_TARGET` in the session that runs it. The other web scripts use it. |
| `check_web.sh` | `check_web.ps1` | `check_web.cmd` | `cargo check` (or `clippy`) of the web build. |
| `build_android.sh` | `build_android.ps1` | `build_android.cmd` | Builds an app as an APK for Android (no Gradle), and installs and runs it in the emulator or on a device. See docs/platforms/android.md. |
| `check_android.sh` | `check_android.ps1` | `check_android.cmd` | `cargo check` (or `clippy`) of the Android code, without the NDK. |
| `remote_android.sh` | `remote_android.ps1` | `remote_android.cmd` | Forwards the remote inspection port of an app on an Android device over USB (`adb forward`), so that `rf-inspect-ui --connect 127.0.0.1:47815` and `rf-inspect --connect` reach it. `--start ID` starts the app with `RF_INSPECT=remote`, `--code` prints the pairing code from its log, `--remove` takes the forward away. `--wifi --start ID` (or `--reverse`, over USB with `adb reverse`) starts `rf-inspect-ui --listen` and the app with `RF_INSPECT=connect`: the app dials the computer. See docs/guide/inspecting.md, "Remote devices". |
| `test_web.sh` | `test_web.ps1` | `test_web.cmd` | Builds the web apps and tests them with Node or Deno, without a browser. |
| `test_web_browser.sh` | `test_web_browser.ps1` | `test_web_browser.cmd` | Builds the modeler for the web and tests File > Open, drops and Save in a headless Chromium (Deno drives it). Skipped without Deno or Chromium. |
| `check_features.sh` | `check_features.ps1` | `check_features.cmd` | Checks the combinations of Cargo features; `size` and `size-only` make the size table. |
| `check_guide.sh` | `check_guide.ps1` | `check_guide.cmd` | Builds and runs the C, C++ and Python code of the guide. |
| `check_warnings.sh` | `check_warnings.ps1` | `check_warnings.cmd` | Builds everything with warnings as errors and fails on any warning: Rust (debug, release, docs, feature combinations, other systems, templates, `examples/ssh-client`), cargo, build scripts and the C and C++ code. Steps can be named: `rust`, `doc`, `features`, `cross`, `templates`, `ssh`, `c`. |
| `check_templates.sh` | `check_templates.ps1` | `check_templates.cmd` | Builds and tests `templates/app` and `templates/plugin`, which are outside the workspace. `clippy` also runs clippy on them. |
| `compile_shaders.sh` | `compile_shaders.ps1` | `compile_shaders.cmd` | Compiles the GLSL shaders to SPIR-V (needs `glslc`). |
| `fetch_unicode_tests.sh` | `fetch_unicode_tests.ps1` | `fetch_unicode_tests.cmd` | Fetches the Unicode bidi test files. |

Only for Windows:

| PowerShell | cmd.exe | What it does |
|---|---|---|
| `compile_shaders_hlsl.ps1` | `compile_shaders_hlsl.cmd` | Compiles the HLSL shaders to bytecode (needs `fxc.exe`). |
| `win_common.ps1` | | Code the PowerShell scripts share. It is not run by itself. |

Not for Windows (no twins):

| Script | Why |
|---|---|
| `build_swift_example.sh` | The Swift example is for macOS and Linux. |
| `compile_metal_shaders.sh` | Metal is on macOS only. |
| `remote_ios.sh` | Forwards the remote inspection port of an app on an iPhone or iPad over USB (`iproxy` of libimobiledevice), for `rf-inspect-ui --connect 127.0.0.1:47815`. `--wifi --start ID` starts `rf-inspect-ui --listen` and the app with `RF_INSPECT=connect`: the app dials the Mac. iOS apps are run from a Mac only. |
| `build_ios.sh` | Builds an app for iOS as an `.app` bundle, signs it and runs it in a simulator or on a device (docs/platforms/ios.md). iOS apps are built on a Mac only. |
| `ios/signing.py` | A helper of `build_ios.sh` for device builds: it picks the provisioning profile, says what the near misses lack and writes the small Xcode project of automatic signing. |
| `tests/build_ios_signing.sh` | Tests the device signing of `build_ios.sh` with fake Mac tools (runs on Linux and macOS). |
| `cargo_bin.py` | A helper of `build_ios.sh` and `build_android.sh` (it finds the package of a name in `cargo metadata`); Python runs on every system. |
| `sign_bundle.sh` | It only runs the `rf-bundle` tool. On Windows run the tool: `cargo run -q --release -p rf-bundle -- keygen -o mykey`, `... -- sign ui.rfb --key mykey.key`, `... -- verify ui.rfb --pub mykey.pub`. |
| `check-apple.sh`, `check_windows.sh` | They check the code of another system from Linux or macOS (`check-apple.sh`: macOS and iOS). On Windows, `cargo check` checks the Windows code. |
| `check_hlsl_on_vulkan.sh` | Runs the HLSL shaders on Vulkan, on Linux. |

The Python scripts (`serve_web.py`, `bloat.py`, `api_inventory.py`,
`wpt_import.py`, the `gen_*.py` and `make_test_*.py` files) are the same on
every system: `python scripts\serve_web.py out\web\showcase`.
`wpt_import.py` turns a part of the Web Platform Tests into the box checks
of `crates/renderfi/tests/wpt` (see the README there).

## What is different on Windows

- **The compiler.** The `.sh` scripts use `cc` and `c++`. The Windows
  scripts use `clang-cl` (on `PATH`, in Visual Studio, in
  `C:\Program Files\LLVM`), else `cl`. Outside a developer prompt they find
  Visual Studio (or the Build Tools) with `vswhere.exe` and load its
  environment. `CC` and `CXX` name another compiler; it must take the
  options of `cl`.
- **The system libraries.** A program that links `renderfi_c.lib` needs
  some Windows libraries. The scripts ask rustc for the list
  (`--print native-static-libs`) and keep it in
  `target\release\renderfi_c.lib.native-libs.txt`.
- **Threads in the C examples.** `hello.c` and `guide.c` use
  `<pthread.h>`. `scripts/windows/pthread.h` is a small one for Windows
  (`pthread_create` and `pthread_join` only).
- **Names.** Programs end in `.exe`: `out\hello_c.exe`,
  `out\angelscript\rf_as_host.exe`. The libraries are `renderfi_c.lib` and
  `renderfi_c.dll`.
- **`--` in PowerShell.** PowerShell takes a bare `--` away before a script
  sees it. Write it in quotes: `scripts\check_web.ps1 clippy '--' -D warnings`.
- **AngelScript** is built with `AS_MAX_PORTABILITY` (its other calling
  conventions need an assembler file with MSVC; the bindings do not use
  them). `JOBS` works with `cl` only; `clang-cl` compiles one file at a time.
- **`build_web`** prints the gzipped size from .NET's gzip, which is a
  little different from `gzip -9`.
- **`check_features size`** shows the peak working set as the resident
  memory. The size limits are those of the Linux builds (they are read from
  `check_features.sh`).

## The test

`cargo test -p rf-util --test script_twins` reads the files in this folder
and fails when a `.sh` script for Windows has no `.ps1` or `.cmd`, when a
twin does not name an option or an `RF_...` variable the `.sh` reads, or when
this file does not list a script. A new script needs its twins, or a place
in that test's list of scripts that are not for Windows.
