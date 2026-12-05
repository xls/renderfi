# Windows

This page is shared by the Windows platform layer (windows, input) and the
Direct3D 12 renderer. Each has its own part.

## The Direct3D 12 renderer (rf-d3d12)

`crates/rf-d3d12` draws renderfi frames with Direct3D 12. It has the same
API as rf-vulkan and rf-metal (`rf_render::gpu::Renderer` and
`RenderTargets`), so rf-app, the modeler, vterm and the profiler use it
without changes. rf-app picks it on Windows: `rf_app::GpuRenderer` is
`D3d12Renderer` there. `RF_RENDERER=cpu` forces the CPU renderer (fatmap) in a build with the feature `cpu-renderer`; the default build has no CPU renderer.

**State: written on Linux, run and tested on Windows by the user.** The code
compiles for `x86_64-pc-windows-msvc` (with the tests, clippy clean) and runs
on Windows. The checklist below is what to repeat on a new machine. Two
things were also tested on Linux:

- The HLSL shaders draw the right pictures. `scripts/check_hlsl_on_vulkan.sh
  --run` compiles them for Vulkan (glslang reads HLSL) and runs all
  rf-vulkan tests with them in place of the GLSL shaders. They pass. The
  Direct3D compiler (fxc) has not seen the shaders yet. It is stricter than
  glslang in places, so a compile error at the first start is possible.
- The COM bindings (`src/sys.rs`) were checked against the Windows headers:
  vtable slots and interface ids by a script, constants and struct layouts
  by hand (the struct sizes are asserted at compile time).

### What it needs

- Windows 10 or later, 64 bit, and an adapter with Direct3D 12 (feature
  level 11.0). Without a GPU it uses the software adapter (WARP).
- No crates and no import libraries. `d3d12.dll`, `dxgi.dll` and
  `d3dcompiler_47.dll` are opened at run time through `rf-syslib`
  (`src/loader.rs`). A program still starts on a machine without them, and
  rf-app then uses the CPU renderer when the build has it (the feature
  `cpu-renderer`); without it rf-app says that no GPU works.
- 3D render targets need Windows 10 version 1703 (they resolve a part of a
  multisampled image, `ResolveSubresourceRegion`).

### Environment variables

| variable | effect |
|---|---|
| `RF_RENDERER=cpu` | rf-app uses the CPU renderer (a build with `cpu-renderer`) |
| `RF_D3D12_DEBUG=1` | turn on the Direct3D debug layer and print its warnings and errors to stderr |
| `RF_D3D12_WARP=1` | use the software adapter (to tell a driver bug from ours, and for machines without a GPU) |
| `RF_D3D12_SHADER_CACHE=0` | do not keep compiled shaders |

### Shaders

The shaders are `shaders/hlsl/*.hlsl`, one file per stage. The UI shaders
(`ui.vs.hlsl`, `ui.ps.hlsl`) are made from the GLSL ones (`shaders/ui.vert`,
`shaders/ui.frag`) by rf-shadergen: change the GLSL and run
`cargo run -p rf-shadergen`, never the HLSL. The 3D shaders (`mesh3d.*.hlsl`)
are still translated by hand. The pixel shader has four variants, made with
defines: plain, `TRANSFORMS`, `EFFECTS` and `LCD`. Each file starts with a
table of its functions and their GLSL counterparts.
`cargo test -p rf-d3d12 --test shader_sync` (it runs on every system) fails
when the function lists or constants of a pair differ, and
`cargo test -p rf-shadergen` when a generated file is not current.

By default the shaders are compiled at run time with `D3DCompile`
(`d3dcompiler_47.dll` is part of Windows 10) and kept in
`%LOCALAPPDATA%\renderfi\shader-cache`. The first start of a program on a
machine compiles the UI vertex shader and the plain pixel shader; the other
variants and the 3D shaders are compiled when a frame first needs them.
Later starts read small files. The cost of the first start is not measured
yet: the zone `d3d12.shader` shows it in the profiler (Ctrl+Shift+P).

To ship a program that never loads the compiler:

```
powershell -ExecutionPolicy Bypass -File scripts\compile_shaders_hlsl.ps1
cargo build -p rf-d3d12 --features precompiled-shaders
```

From cmd.exe, `scripts\compile_shaders_hlsl.cmd` runs the same script.

The script needs `fxc.exe` (Windows SDK) and writes `shaders\hlsl\*.cso`.

### How it maps to Vulkan

| rf-vulkan | rf-d3d12 |
|---|---|
| push constants | root constants (b0) |
| the clip table: a storage buffer in set 0 | a structured buffer (t0), bound by its address (a root SRV) |
| mask page and color page: sets 1 and 2 | two descriptor tables (t1, t2) in one heap of texture views |
| a sampler in each descriptor | one static linear sampler (s0, trilinear), only used for render targets |
| mipmaps of a render target: `vkCmdBlitImage`, level into level | no such command: each level is drawn from the one before with the plain UI pipeline (one quad, `rf_render::gpu::mipmap_quads`); a target has a view of every level |
| the dummy textures of a batch without a page | views of no texture (they read as zeros) |
| image layouts | resource states |
| one fence per frame in flight | one fence for the queue; each frame keeps the value it waits for |
| dynamic cull mode in the 3D pipeline | two pipelines |
| resolve in the render pass | `ResolveSubresourceRegion` after the pass |
| `VK_EXT_calibrated_timestamps` | `ID3D12CommandQueue::GetClockCalibration` |

Frame pacing, the draw call of each batch, the layout of atlas uploads,
which render targets a frame fills, the mesh cache and the GPU zones of the
profiler are shared code (`crates/rf-render/src/gpu/backend.rs`).

### Not done

- **Vulkan on Windows.** rf-vulkan compiles for Windows and loads
  `vulkan-1.dll`, but it has no Win32 surface (`VK_KHR_win32_surface`), and
  rf-app picks one GPU backend per system at build time. So on Windows the
  choice is Direct3D 12 or the CPU.
- **The window.** rf-platform has no Windows backend on this branch. rf-app
  expects `RawHandle::Win32 { hwnd, hinstance }` from it (added to
  rf-platform's `RawHandle`).
- A lost device (`DXGI_ERROR_DEVICE_REMOVED`, for example after a driver
  update) is reported as an error from `present`. The renderer is not made
  again by itself.

### Test checklist

Run these on Windows, in this order. Each step says what to look for.
Start with the debug layer on: install the optional Windows feature
"Graphics Tools" (Settings, Optional features), then
`set RF_D3D12_DEBUG=1`.

1. **It builds and links.** `cargo build -p rf-d3d12 -p rf-app`. fatmap
   needs a C compiler that is not MSVC (see `crates/fatmap-sys/build.rs`):
   use the `x86_64-pc-windows-gnu` target or clang.
2. **The shaders compile.** `cargo test -p rf-d3d12 --lib -- --nocapture`.
   The one test makes a renderer, so it compiles the UI shaders with fxc. A
   shader error prints the compiler's message with the file and line. Send
   that message back; a fix is usually one line in `shaders/hlsl`.
3. **The GPU compare tests.** `cargo test --release -p rf-d3d12 --
   --nocapture`. These are the tests rf-vulkan runs: the same display lists
   drawn by Direct3D and by fatmap must agree (rectangles, borders,
   gradients, shadows, clips, text, LCD text, paths, images, transforms,
   render targets, 3D scenes, the modeler UI, GPU timing). On a failure the
   pictures are in `out\gpu\` (`*-fatmap.png`, `*-d3d12.png`, `*-diff.png`).
   `set RF_GPU_KEEP=1` keeps them for passing tests too.
4. **The same on WARP.** `set RF_D3D12_WARP=1` and run step 3 again. If a
   test fails on the GPU and passes on WARP, suspect the driver.
5. **The debug layer is quiet.** With `RF_D3D12_DEBUG=1`, steps 2 to 4 must
   print no line that starts with `[d3d12 error]` or `[d3d12 warning]`.
   (A warning about a clear color that differs from the one at creation is
   filtered out: the clear color is the caller's.) The test in step 2 also
   asserts that the layer counted no error.
6. **A window: the modeler.** When rf-platform has its Windows backend:
   `cargo run --release -p modeler`. The title or log shows
   "Direct3D 12 on <GPU name>". Check: the frame looks like on Linux
   (`docs/images/modeler.webp` shows it with one view); the four 3D views show the scene with smooth
   edges (4x MSAA) and turn when dragged; resizing the window is smooth and
   never shows a stretched or black frame for long; minimizing and
   restoring works; the window can be covered and uncovered.
7. **Vsync and pacing.** In the modeler open the profiler (Ctrl+Shift+P).
   Frames come at the screen's rate. The flame chart has a "GPU" lane with
   `gpu.frame`, `gpu.upload`, `gpu.ui_pass` and `gpu.mesh3d` zones that lie
   under the CPU zones `d3d12.record` and `d3d12.submit` in time (a little
   later, never before).
8. **HiDPI.** Move the window between a 100 % and a 150 % or 200 % screen.
   Text and edges stay sharp (not scaled up), sizes in logical pixels stay
   the same, and the swapchain follows the new pixel size at once.
9. **LCD text.** On a screen with RGB stripes and ClearType on, text on
   opaque backgrounds has colored fringes when magnified (Windows
   Magnifier) and looks sharper than gray text. Text inside a rotated or
   scaled part is gray. On a 90 degree rotated screen the fringes must not
   be horizontal: text is gray, or follows the vertical stripe order.
10. **vterm.** `cargo run --release -p vterm`: text is sharp, scrolling a
    full screen of text stays at the screen's rate.
11. **The CPU fallback.** `set RF_RENDERER=cpu` and start the modeler
    with the CPU renderer (`cargo run --release -p modeler --features
    cpu-renderer`): it says "CPU (fatmap)" and looks the same.
12. **Precompiled shaders.** Run `scripts\compile_shaders_hlsl.ps1`, build
    with `--features precompiled-shaders`, run step 3 again.
13. **Numbers.** `cargo test --release -p rf-d3d12 --test modeler --
    --nocapture` and `--test views` print frame times. Compare with
    rf-vulkan on the same machine if it has Vulkan: the CPU side (build,
    record, submit) should be about the same.
14. **Mipmaps of render targets**. In step 3 look
    at `a_target_shown_smaller_is_read_from_its_mipmaps` (test `targets`):
    `out\gpu\target-mipmaps-d3d12.png` must show three even gray squares,
    no stripes. This is the one part with code only Direct3D has
    (`TargetTexture::make_mipmaps` in `src/targets.rs`): each level is a
    render target while the level before is read. With the debug layer on
    it must print no error about resource states or about a texture bound
    as render target and shader resource at once. Also check
    `mesh3d_matches_soft3d` (the orange slab: lighting with the normal
    matrix, 32 root constants) and the tests named below.
15. **The other new shader paths** (they passed on Vulkan with the HLSL):
    `rounded_clips_keep_their_corners_through_rotation`,
    `a_large_image_shows_no_seam_inside_a_rotation`,
    `image_opacity_matches`, `images_shown_smaller_are_read_from_smaller_copies`
    and `lcd_text_stays_lcd_inside_a_move` in test `compare`. fxc must
    accept `SampleGrad` and the 112 byte clip entry (seven `float4`).

## The platform layer (rf-platform)

The Windows platform layer is `crates/rf-platform/src/backend/windows/`:
Win32 windows, input, input methods, the clipboard, drag and drop and the
desktop settings. It uses no crates; the Win32 declarations are written by
hand in `ffi.rs`.

**State: written on Linux, run and tested on Windows by the user.** The code
compiles for `x86_64-pc-windows-msvc` (check and clippy are clean). The parts
without Win32 calls (key tables, UTF-16, clipboard data layouts, frame
pacing, popup placement) have unit tests that run on every OS. The rest
runs on Windows: the checklist at the end of this page is what to repeat on
a new machine.

Needs Windows 10 version 1703 or later (per-monitor DPI, version 2).

### Build

1. **Rust.** Install the MSVC toolchain with rustup (`rustup default
   stable-x86_64-pc-windows-msvc`) and the "Desktop development with C++"
   part of Visual Studio or the Build Tools (the linker and the Windows
   SDK).
2. **The C compiler for fatmap.** `fatmap-sys` compiles the vendored CPU
   renderer (C11). It looks for a compiler in this order:

   | compiler | how to get it | note |
   |---|---|---|
   | `$CC` (with `$AR`) | set them yourself | any of the two below, by path |
   | `clang-cl` (with `llvm-lib`) | add the Visual Studio component "C++ Clang Compiler for Windows" (Visual Studio Installer, Individual components). It is found by itself through `vswhere.exe`. A `clang-cl` on `PATH` or in `C:\Program Files\LLVM` is found too | preferred: its code is faster, it finds Visual Studio's headers by itself, full C11, works from any prompt |
   | `cl` (with `lib`) | comes with "Desktop development with C++"; found by itself, or start an "x64 Native Tools Command Prompt for VS" | works, but slower code. The build output of `fatmap-sys` has one line that says so (`cargo build -vv` shows it; it is not a cargo warning). Needs Visual Studio 2019 version 16.8 or later for C11 |

   fatmap itself is tested with MSVC 19.5x and with clang.

   - `RF_BUILD_VERBOSE=1` prints the compiler, its flags for each SIMD level
     and the archiver in the build output.
   - Both compilers build all SIMD kernels (SSE2, AVX2, AVX-512). fatmap
     picks one when the program starts. `RF_PLATFORM_LOG=1` (or
     `RF_RENDER_LOG=1`) prints the choice and the number of CPU cores when
     the first CPU renderer is made, for example
     `fatmap 0.13.0, SIMD avx2 (best for this CPU: avx2), 32 CPU cores, threads on`.
   - `fatmap.lib` is about 4 MB: `/Z7` puts the debug information into the
     object files. It is not linked into the program.
   - A new `CC` or `AR` makes cargo build fatmap again.
     `cargo clean -p fatmap-sys` cleans only the dev profile; add
     `--release` for a release build.
3. **Build and run.**

   ```bat
   scripts\bootstrap.cmd          rem fatmap: only for the tests and the feature cpu-renderer
   cargo run --release -p modeler
   cargo run --release -p multiwindow
   cargo run --release -p rf-platform --example platform_window
   ```

   The last one is the smallest test: one window, a moving gradient drawn
   on the CPU, and every input event printed.

If the build of `fatmap-sys` fails, the message shows the compiler's own
output. "failed to run the C compiler": neither `clang-cl` nor `cl` is on
`PATH`.

#### The scripts on Windows

Each script in `scripts/` that applies on Windows has a twin for PowerShell
(`.ps1`) and one for cmd.exe (`.cmd`), with the same name, the same
arguments, the same output and the same exit code as the `.sh` file:

| Linux, macOS | Windows, cmd.exe | Windows, PowerShell |
|---|---|---|
| `scripts/bootstrap.sh` | `scripts\bootstrap.cmd` | `scripts\bootstrap.ps1` |
| `scripts/build_c_example.sh window` | `scripts\build_c_example.cmd window` | `scripts\build_c_example.ps1 window` |
| `scripts/build_cpp_example.sh` | `scripts\build_cpp_example.cmd` | `scripts\build_cpp_example.ps1` |
| `scripts/build_angelscript_example.sh --no-test` | `scripts\build_angelscript_example.cmd --no-test` | `scripts\build_angelscript_example.ps1 --no-test` |
| `scripts/check_guide.sh` | `scripts\check_guide.cmd` | `scripts\check_guide.ps1` |
| `scripts/check_features.sh size` | `scripts\check_features.cmd size` | `scripts\check_features.ps1 size` |
| `scripts/build_web.sh showcase` | `scripts\build_web.cmd showcase` | `scripts\build_web.ps1 showcase` |

[scripts/README.md](../../scripts/README.md) has the full list. The scripts
work from any folder and need no administrator rights. The ones that
compile C or C++ find the compiler as `fatmap-sys` does (`CC` or `CXX`,
else `clang-cl`, else `cl`; Visual Studio through `vswhere.exe`), also
outside a developer prompt.

When PowerShell does not allow scripts ("running scripts is disabled on
this system"), use the `.cmd` file, or run the script for this one time
with the policy passed on the command line. That changes no setting:

```bat
powershell -ExecutionPolicy Bypass -File scripts\build_c_example.ps1 window
```

**State: written on Linux (there is no PowerShell there), run on Windows by the user.** A
test (`cargo test -p rf-util --test script_twins`) checks only that the
twins are there and name the same options. Run each one once on a new Windows machine.

#### Checking Windows code on Linux or macOS

```sh
rustup target add x86_64-pc-windows-msvc
scripts/check_windows.sh            # cargo check of the platform, the apps and what is between
scripts/check_windows.sh clippy
```

The script sets `RF_CHECK_ONLY=1`: `fatmap-sys` then compiles no C code and
gives no library to link. That is only good for `cargo check` and
`cargo clippy`; a real build with it fails at link time.

### Renderers

`rf_app::Renderer::new` tries, in this order (`rf_app::RendererKind::order`):

| renderer | note |
|---|---|
| Direct3D 12 (`rf-d3d12`) | the GPU renderer of a Windows build; see the first part of this page |
| CPU (fatmap, shown with GDI `SetDIBitsToDevice`: only the boxes that changed are copied) | always works |

Start with `RF_RENDERER=cpu`: it only needs the platform layer to be
right. Then test without it.

`rf-vulkan` also has a Win32 surface (`create_win32_target`), but a
Windows build of rf-app does not use it (one GPU renderer per build).

### The apps

- **modeler, multiwindow, nodegraph**: should run as on Linux.
- **vterm**: runs the shell on ConPTY (`crates/rf-term/src/pty_windows.rs`,
  Windows 10 version 1809 or later). The shell is `$SHELL` when it names a
  program found on Windows, else PowerShell 7 (`pwsh.exe`), else Windows
  PowerShell, else `%COMSPEC%` (`cmd.exe`). ConPTY gives no pixel size, so
  programs that ask for the cell size in pixels get none.
- **Screen readers** (Narrator, NVDA): not yet. `crates/rf-access/src/
  backend/uia.rs` has the plan for the UI Automation backend.

### How it works

The module documentation has the details; start with
`backend/windows/mod.rs`. In short:

| part | how |
|---|---|
| message loop | `MsgWaitForMultipleObjectsEx` with a high-resolution timer for short timeouts; idle uses no CPU |
| waking from other threads | `Waker::wake` posts a message to a hidden message-only window |
| resize and move | the message loop runs on its own stack (a fiber), so the app keeps drawing while Windows is inside its resize loop (`fiber.rs`) |
| DPI | per-monitor aware, version 2. `WM_DPICHANGED` takes the suggested rectangle and sends `Resized` with the new scale |
| sizes | Windows counts in device pixels; `Window::physical_size` is the exact client size, (0, 0) while minimized |
| keyboard | `WM_KEYDOWN` gives `Key`, `WM_CHAR` gives `Text` (UTF-16 pairs joined). AltGr is not Ctrl+Alt for the app (`input.rs`) |
| input methods | IMM32: the app draws the pre-edit, the system shows the candidate list at the caret (`ime.rs`). TSF is later work |
| clipboard | text, HTML ("HTML Format"), PNG ("PNG"), files (`CF_HDROP`), own formats by MIME name (`formats.rs`) |
| drag and drop | OLE: an `IDropTarget` per window, `DoDragDrop` for drags out; COM by hand (`dnd.rs`, `com.rs`) |
| popups | owned windows that never become active; a menu gets the keys of its parent (`window.rs`) |
| touch and pens | pointer messages (`WM_POINTERDOWN`, `WM_POINTERUPDATE`, `WM_POINTERUP`, `WM_POINTERLEAVE`, `WM_POINTERCAPTURECHANGED`; Windows 8 and later): every finger with its own id, a pen with its hover and its barrel button (a right press), `GetPointerType` for the device. A cancelled pointer (a palm, an edge swipe) or a lost capture ends with `PointerPhase::Cancelled`. The mouse and a touchpad stay on the mouse messages (no `EnableMouseInPointer`); mouse messages that Windows makes of a touch or a pen (`MI_WP_SIGNATURE`) are dropped. No pressure and no tilt yet (`input.rs`, `win_pointer.rs`) |
| pointer lock | `Window::set_pointer_lock`: `ClipCursor` holds the cursor on one pixel (set again after a move or resize), no cursor is shown, and raw mouse input (`RegisterRawInputDevices`, `WM_INPUT`) gives the moves as `PointerDelta`; `WM_KILLFOCUS` ends it (`input.rs`) |
| dark mode | the title bar follows the system (`DWMWA_USE_IMMERSIVE_DARK_MODE`). The open and save dialogs, menus and scroll bars of the process follow it too: at start we call `SetPreferredAppMode(AllowDark)` (ordinal 135 of `uxtheme.dll`, `AllowDarkModeForApp` on version 1809) and `FlushMenuThemes` (136). Nothing happens on a build before 17763 or when the export is missing. `RF_COLOR_SCHEME` or `Platform::set_preferred_dark` force dark or light (`darkmode.rs`); `Platform::appearance()` has dark or light, the accent color, less motion, high contrast and less transparency ("Transparency effects" off, the registry's `EnableTransparency`) (`settings.rs`) |
| LCD text | `Window::subpixel()` from the ClearType settings and the monitor's rotation |

Environment variables for debugging:

| variable | effect |
|---|---|
| `RF_PLATFORM_LOG=1` | prints what the backend does to stderr: sizes, DPI changes, focus, IME steps, settings, drag and drop calls. No typed or copied text is printed, only lengths |
| `RF_WIN32_FIBERS=0` | runs the message loop on the app's stack. The app then does not draw during a resize. Use it to see whether a problem comes from the fibers |
| `RF_RENDERER=cpu` | the CPU renderer |
| `RF_COLOR_SCHEME=dark` or `light` | overrides the system's dark mode for `Platform::appearance()` |
| `RF_SUBPIXEL=rgb`, `bgr`, `vrgb`, `vbgr`, `none` | overrides the stripe order for LCD text |
| `RF_PLATFORM=headless` | no real windows |

Known gaps: no drag icon when dragging out; images from programs that only
offer `CF_DIBV5` (not "PNG") cannot be pasted; a text field inside a popup
gets no input method pre-edit; no pen pressure and tilt; no window icon.

### The app lifecycle

What Windows tells about the app's life (`rf_platform::Lifecycle`, see [the guide](../guide/app-lifecycle.md)):

| change | from |
|---|---|
| `Hidden`, `Shown` | `WM_SIZE` with `SIZE_MINIMIZED` and back, and `set_visible`. Windows does not tell an app that its window is covered or on another virtual desktop. |
| `Freeze`, `Resume` | `WM_POWERBROADCAST`: `PBT_APMSUSPEND`, `PBT_APMRESUMEAUTOMATIC` (once per change, not once per window) |
| `QuitRequested` | `WM_QUERYENDSESSION` (log off, shut down), once until the session ends or the end is cancelled. With `Platform::set_prevent_quit(true)` the window answers FALSE and `ShutdownBlockReasonCreate` shows "Unsaved work". |
| `LowMemory`, `Online`, `Offline` | not sent yet (the memory resource notification and the network list manager need a wait of their own) |

Maximize is `ShowWindow` with `SW_MAXIMIZE` and `SW_RESTORE`, read with `IsZoomed`. `Platform::monitors` gives every monitor of `EnumDisplayMonitors` with its device name (`\\.\DISPLAY1`), its rectangle in device pixels and its DPI from `GetDpiForMonitor`.


### Network: kept connections and the cache

rf-http and rf-net keep one WinHTTP session for the process, so connections are
used again, and they share one HTTP cache. This code is type-checked from Linux and never ran. Run the list
[What to test on each system](../guide/networking.md#what-to-test-on-each-system) on Windows.
What is special here: HTTP/2 needs Windows 10 1607 or newer and HTTP/3
Windows 11 or Server 2022 (an older Windows speaks HTTP/1.1, and
`res.http_version` is then 0 or 11); WinHTTP has no brotli; requests that
accept any certificate and streamed requests use sessions of their own.
Look at the connections with `netstat -n` or Resource Monitor while the
requests run.

### Manual test checklist

Run `cargo run --release -p rf-platform --example platform_window` for the input
tests (it prints the events), and the modeler or multiwindow for the rest.
Run each test once with `RF_RENDERER=cpu` and once without. If something
fails, run again with `RF_PLATFORM_LOG=1` and keep the output.

**Window**

- [ ] The window opens with the asked size, has a title, and shows the UI
      at once (no white or black window that stays).
- [ ] Resize by dragging a border: the content follows *while* dragging,
      without black bars or stretched content. The same with
      `RF_WIN32_FIBERS=0` shows the difference (content only updates at
      the end).
- [ ] Move the window by its title bar: animations keep running.
- [ ] Minimize and restore; maximize and restore; Win+Left / Win+Right.
      No error messages on stderr while minimized.
- [ ] The close button, Alt+F4 and "Close" in the taskbar all close the app.
- [ ] Alt alone, and F10, do not freeze the app or eat the next key.
      Alt+Space opens the window menu.
- [ ] Idle: with nothing moving, the Task Manager shows 0% CPU.
- [ ] A background thread's `Waker::wake` wakes the loop (the modeler's
      asset loading, or any app that loads over HTTP).

**DPI**

- [ ] On a 150% monitor the UI is sharp and has the right size (not tiny,
      not blurred).
- [ ] Two monitors with different scales: drag the window from one to the
      other. It changes size once, stays under the pointer, and the
      content is sharp on both. The example prints `Resized` with the new
      `scale`.
- [ ] Change the scale of the monitor in the Windows settings while the
      app runs: the app follows.

**Dark mode and settings**

- [ ] With Windows in dark mode ("Choose your default app mode"), the
      title bar is dark. Switch to light while the app runs: the title bar
      follows.
- [ ] With Windows in dark mode, the open and save dialogs (`rf-services`)
      are dark. Switch to light: the next dialog is light. With
      `RF_COLOR_SCHEME=light` in dark Windows, the dialog is light.
- [ ] `Platform::appearance()` gives the right `dark` and `accent`, and
      `reduced_motion` follows "Animation effects" (Accessibility, Visual
      effects), `high_contrast` follows a contrast theme. (Print it from a
      small test app; the apps do not use it yet.)

**Mouse**

- [ ] Move, left, right and middle click, the two side buttons (reported
      as `Other(8)` and `Other(9)`).
- [ ] Press a button inside the window, drag outside and release: the
      window still gets the moves and the release, then `PointerLeft`.
- [ ] Moving out of the window without a button gives `PointerLeft`.
- [ ] Wheel up and down scrolls the right way; a touchpad scrolls smoothly
      in small steps; horizontal scrolling (touchpad or tilt wheel) goes
      the right way.
- [ ] Cursors: the text cursor over text fields, resize cursors on
      splitters, the hand on links.
- [ ] Pointer lock (the `window` example, key L): the cursor goes away,
      `PointerDelta` events come and no `PointerMoved`, the gradient
      follows the mouse without end in both directions, clicks and the
      wheel still print. L again: the cursor is back where it was.
- [ ] While locked, Alt+Tab away: `PointerLockChanged { locked: false }`
      is printed and the cursor is free and visible in the other program.
      The same with the Windows key and with Win+Left (the window moves:
      the cursor stays hidden and held).
- [ ] Over a remote desktop session (positions instead of moves): the
      deltas are small and follow the hand, with no jump at the start.

**Touch and pens** (a touch screen, a pen; run the showcase with
`RF_PLATFORM_LOG=1`)

- [ ] One finger drags a list: it scrolls and flings, and nothing is
      clicked. A tap on a button clicks once (not twice: no mouse click
      comes too). The cursor does not jump to the finger.
- [ ] Two fingers at once: a two-finger drag on a list scrolls it, and
      no click comes after it. A third finger does nothing bad. The cards
      of `input/swipe` follow one finger sideways.
- [ ] A finger held still opens the context menu once (from the engine;
      the system's press-and-hold right click does not come too).
- [ ] An edge swipe (the action center) during a drag ends the press
      without a click.
- [ ] A touch outside an open menu closes it.
- [ ] A pen hovers: `:hover` follows it without touching. A pen tap
      clicks; a drag scrolls. With the barrel button held, a pen tap is a
      right click. The pen leaving the range removes the hover.
- [ ] The mouse and a precision touchpad work as before (moves, clicks,
      two-finger scrolling) while a touch screen is attached.
- [ ] At 150 % and 200 % scale, the finger hits what is under it (the
      positions are in logical pixels).

**Keyboard**

- [ ] Letters, digits, punctuation, Shift and Caps Lock type the right
      text. Enter, Tab, Backspace, Delete, arrows, Home, End, Page Up and
      Down, Insert, Escape, F1 to F12 arrive as keys.
- [ ] Shortcuts: Ctrl+C, Ctrl+V, Ctrl+Z work and type no character.
- [ ] Key repeat: holding a key gives `repeat: true` events.
- [ ] The keypad with Num Lock on (digits, as `Key::Numpad`) and off (arrows).
- [ ] A layout with AltGr (German: AltGr+Q is `@`, AltGr+E is `€`): the
      character is typed and no Ctrl+Alt shortcut runs. The example
      prints the key events with `ctrl: false, alt: false`.
- [ ] Dead keys (German or US-International: `´` then `e` gives `é`).
- [ ] An emoji from the emoji panel (Win+.) arrives as one `Text` event.

**Input method (Japanese)**

Add "Japanese, Microsoft IME" in the Windows language settings, switch to
it with Win+Space, and turn on Hiragana (Alt+`).

- [ ] Click a text field and type `nihongo`: the pre-edit にほんご shows
      inside the field, underlined, at the caret.
- [ ] Space converts (日本語), and the candidate list opens right below
      the text, not in a corner of the screen and not over the text.
- [ ] Enter commits: the text is in the field exactly once.
- [ ] Escape during composition removes the pre-edit.
- [ ] Clicking elsewhere during composition leaves no stale pre-edit.
- [ ] Outside a text field the input method is off: keys are shortcuts.

**Clipboard**

- [ ] Copy text in the app, paste into Notepad: the same text, with line
      breaks. Copy in Notepad, paste in the app. Try text with umlauts,
      Japanese and an emoji.
- [ ] Copy something in a browser, then `request_clipboard_data` with
      `text/html` gives the HTML fragment.
- [ ] Copy files in the Explorer: `text/uri-list` gives `file:///C:/...`
      lines.
- [ ] Copy an image in a browser: `image/png` gives a PNG.

**Drag and drop**

- [ ] Drag a file from the Explorer over the window: the app gets
      `DragEnter` with `text/uri-list`; the cursor shows "copy" where the
      UI takes it and "no" where it does not; dropping gives the path.
- [ ] Drag selected text from a browser or WordPad into the app.
- [ ] Drag out of the app (multiwindow: a color swatch) into another program, and onto another window of the same app.
- [ ] Escape during a drag out cancels it (`DragEnded` with no action).

**Several windows and popups**

- [ ] multiwindow: both windows draw and take input; closing the palette
      does not close the canvas.
- [ ] Right-click the canvas: the menu opens at the pointer, may reach
      out of the window, and stays on the screen near its edges. The
      canvas title bar stays active.
- [ ] Arrow keys and Enter go to the open menu. A click outside, a click
      on the title bar, and Alt+Tab all close it.

**LCD text**

- [ ] With ClearType on, text has colored edges under a magnifier in the
      order of the screen; with ClearType off it is gray. On a monitor
      turned to portrait the stripes run vertically: if text looks worse
      there than with `RF_SUBPIXEL=none`, the rotation rule in
      `settings.rs` (`MonitorInfo::subpixel`) has the two portrait
      directions swapped.

## Logins and secrets

rf-services' `credentials::SystemStore` (the feature `credentials`; C:
`rfSetCredential` and the other credential functions) keeps secrets in
the Credential Manager (`CredWriteW`, `CredReadW`, `CredDeleteW`,
`CredEnumerateW`) as generic credentials of the user on this computer.
The target name is `service/account` (a `/`, `%` or `*` in the service is
written `%2F`, `%25`, `%2A`); the Credential Manager of the Control Panel
shows them under Windows Credentials. A secret has at most 2560 bytes.
Windows has no system password picker for apps: `Services::pick_password`
fails at once. Password managers fill renderfi's fields through UI
Automation (`IsPassword`, the Value pattern). Secrets behind biometry
(`Services::biometric`, C `rfBiometric`) are not there yet: Windows Hello
(`KeyCredentialManager`, `UserConsentVerifier`) is a WinRT API, which
renderfi does not reach. The biometry is `None`, and a set or a get
fails. See [credentials.md](../guide/credentials.md).

## CPU renderer: open work

The state of the CPU renderer (`RF_RENDERER=cpu`) after the work of
2026-11-27, done on Linux. Nothing of it ran on Windows yet. This is the
list for the next session on a Windows PC. `docs/DESIGN.md` section 4.2
says how the renderer works.

### What is done

- **fatmap 0.13: no large allocations per frame, and a scissor.** A round
  clip had a mask of the size of the window, allocated and freed in every
  pass; the Windows heap gives such blocks back to the system, so every
  frame paid page faults for them (67,000 per frame in the modeler's
  slider drag at 4K, measured on the Windows PC with fatmap 0.12). Now a
  mask is as large as its clip and fatmap keeps masks and buffers for the
  next frame (`RF_CPU_CACHE_MB`, 96 MB by default). Changed boxes are
  drawn in place with `fm2d_set_scissor`; the second surface and the copy
  are gone. On Linux with a heap that gives memory back like the Windows
  one, the slider drag at 4K went from 23 ms and 17,000 page faults to
  1 ms and 17. Not measured on Windows yet: run `cpu_bench` there and
  compare the page faults per frame.
- **A crash is fixed.** `Soft3d::resize` (the CPU 3D views of the modeler)
  freed its color and depth buffers before fatmap copied the last MSAA
  samples into them: fatmap wrote into freed memory each time a 3D view
  changed size (a dock splitter drag). Windows stops the program for that
  (`STATUS_HEAP_CORRUPTION`); glibc mostly does not notice. An address
  sanitizer build of fatmap shows it at the first resize. Tests:
  `a_view_that_changes_size_every_frame` (rf-render) and
  `a_splitter_drag_with_the_cpu_renderer` (modeler).
- **Only what changed is drawn** (`FatmapRenderer::render_changes`), and
  the result is the same as a full frame, bit for bit.
- **Round clips cost much less.** For fatmap a round clip is a mask of the
  size of the window, allocated and cleared for every clip in every frame
  (8 MB at 3840x2160). The modeler has 34 of them. Clips that change
  nothing are left out now; 7 of the 34 still need a mask. On
  Windows a block of that size comes from `VirtualAlloc` each time, so
  this was most likely the largest part of the 27 to 70 ms per frame.
- **Buffers are kept**: the fatmap canvas (its command list and the
  rasterizers of all worker threads) and the images of text lines live
  from frame to frame.
- **GDI copies only the changed boxes** (`Window::present_damaged`).
- **The build finds Visual Studio's clang-cl.**

### Measure first

1. `cargo run --release -p renderfi --example cpu_bench` (no window). It
   prints, for the modeler and the skin gallery at 1920x1080 scale 1,
   2560x1440 scale 1.5 and 3840x2160 scale 2: a full frame, each kind of
   command alone, the round clips that still need a mask, and the frames
   of a hover, a click, a slider drag, a scroll and an animation with
   their `cpu.*` zones and allocations per frame. `RF_BENCH_FULL=1` draws
   every frame in full. Compare with the Linux numbers in
   `docs/DESIGN.md` section 4.2: the PC is faster, so each number should
   be lower. A number that is much higher is the next thing to look at.
2. `RF_PLATFORM_LOG=1 RF_RENDERER=cpu cargo run --release -p modeler`:
   check the line `rf-render: CPU renderer: ...`. It must say `avx2` (or
   `avx512`) and the real number of cores. `SIMD scalar` or `sse2` on a
   modern CPU means the kernels were not built or not picked.
3. `RF_BUILD_VERBOSE=1 cargo build --release -p fatmap-sys` (after
   `cargo clean --release -p fatmap-sys`): which compiler was used. Then
   the bench once with `cl` and once with clang-cl (`CC` picks one).
4. In the app with the profiler: the zones `cpu.render`, `cpu.damage`,
   `cpu.record`, `cpu.flush`, `cpu.text`, `cpu.shadow`,
   `cpu.image` and `cpu.present`. `RF_SHOW_DAMAGE=1` tints what is drawn
   again: a hover should tint a button, not the window.

### Allocations per frame (Linux, modeler at 3840x2160 scale 2)

- Rust side: 2 to 4 allocations for a hover or a click (0.5 to 0.9 KB,
  from the damage list and the tracker).
- fatmap surfaces: 0 for a hover, a click and an animation; one or two
  per line of text that changed (a slider that shows its value: about 9).
- Not counted by the bench: fatmap's own `malloc` calls. Since fatmap
  0.13 a frame that draws what the last one drew makes none: clip masks
  are as large as their clip and are kept for the next frame, like the
  command list and the workers' buffers. What is left is the pattern copy
  of a picture that fills a round clip (once per picture version) and the
  paths and gradients renderfi makes per frame (small). The bench prints
  page faults per frame: near 0 for a hover, a click and an animation.

### Not done

- **A DXGI flip-model swapchain for CPU frames.** `present` still uses
  GDI (`SetDIBitsToDevice`), now for the changed boxes only. A flip-model
  swapchain (a D3D11 device, WARP when there is no GPU; upload the changed
  boxes with `UpdateSubresource`, `Present1` with dirty rectangles; each
  back buffer is two frames behind, as on Wayland in
  `backend/wayland/mod.rs`) would let the compositor show the frame
  without a copy. It was not written: it is about 300 lines of COM calls
  that could only be type-checked here. Measure `cpu.present` first; GDI
  with small boxes may be fast enough.
- **macOS** still gives the layer a new image of the whole frame.
- **GPU backends** do not use the damage yet. `Renderer::damage` and
  `rf_render::DamageTracker` are there for them.

### Suspects for the rest of the gap to Linux

In the order to check:

1. **Large allocations per frame** (`VirtualAlloc`, fresh pages, page
   faults): the clip masks that are left, new text line images, shadow
   images of a panel that changes size (one image of the panel's size per
   new size, computed pixel by pixel on one thread: slow in a splitter
   drag), the pixels of a CPU 3D view (`Soft3d::pixels` makes a new `Vec`
   and `Ui::set_image` a new surface for each new picture).
2. **cl against clang-cl** for the code that is not a SIMD kernel
   (flattening paths, the edge lists, the coverage accumulation).
3. **The thread pool on Windows** (`fm_thread.c`): how workers wake up
   (events or spinning), and whether 32 threads for a small frame cost
   more than they give. Boxes under 256x256 pixels are drawn on the
   calling thread already (`THREADED_PIXELS` in `fatmap.rs`).
4. **`cpu.present`**: the GDI copy. A full-window `SetDIBitsToDevice` at
   3840x2160 is a 33 MB copy plus the compositor's copy.
5. **The Windows timer and frame pacing** (`backend/pacer.rs`): time
   between frames that is not render time.

### Crashes: what else was checked

- Every surface and buffer that crosses to fatmap is made and freed by
  fatmap (`fm_surface_create` / `fm_surface_destroy`), or wrapped and
  owned by Rust (`Surface::untouched`: fatmap frees only its header). No
  memory is allocated on one side and freed on the other.
- The splitter drag stress (all cores, MSAA views, 300 frames) and all
  rf-render tests ran clean with an address sanitizer build of fatmap
  after the fix. The sanitizer saw only fatmap's C code, not Rust code.
- Not checked on Windows: the stack. The main thread and the message
  loop's fiber have 1 MB each (`fiber.rs`), Linux has 8 MB. fatmap has no
  large arrays on the stack (the largest is about 10 KB). If a crash
  stays, get its exit code: `0xC00000FD` is a stack overflow,
  `0xC0000374` heap corruption, `0xC0000005` an access violation; and run
  once with `RF_WIN32_FIBERS=0`.
