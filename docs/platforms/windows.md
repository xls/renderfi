# Windows

This page is shared by the Windows platform layer (windows, input) and the
Direct3D 12 renderer. Each has its own part.

## The Direct3D 12 renderer (rf-d3d12)

`crates/rf-d3d12` draws renderfi frames with Direct3D 12. It has the same
API as rf-vulkan and rf-metal (`rf_render::gpu::Renderer` and
`RenderTargets`), so rf-app, the modeler, vterm and the profiler use it
without changes. rf-app picks it on Windows: `rf_app::GpuRenderer` is
`D3d12Renderer` there. `RF_RENDERER=cpu` forces the CPU renderer (fatmap).

**State: written and type-checked on Linux, never run.** The code compiles
for `x86_64-pc-windows-msvc` (with the tests, clippy clean). Nothing was
linked or started: the checklist below is the first real test. Two things
were tested on Linux:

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
  rf-app then uses the CPU renderer.
- 3D render targets need Windows 10 version 1703 (they resolve a part of a
  multisampled image, `ResolveSubresourceRegion`).

### Environment variables

| variable | effect |
|---|---|
| `RF_RENDERER=cpu` | rf-app uses the CPU renderer |
| `RF_D3D12_DEBUG=1` | turn on the Direct3D debug layer and print its warnings and errors to stderr |
| `RF_D3D12_WARP=1` | use the software adapter (to tell a driver bug from ours, and for machines without a GPU) |
| `RF_D3D12_SHADER_CACHE=0` | do not keep compiled shaders |

### Shaders

The shaders are `shaders/hlsl/*.hlsl`: hand translations of the GLSL
shaders, one file per stage. The pixel shader has three variants, made with
defines: plain, `TRANSFORMS` and `LCD`. Each file starts with a table of its
functions and their GLSL counterparts, and a list of what differs and why.
`cargo test -p rf-d3d12 --test shader_sync` (it runs on every system) fails
when the function lists or constants of a pair differ.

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
   (`docs/modeler-m1.png`); the four 3D views show the scene with smooth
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
11. **The CPU fallback.** `set RF_RENDERER=cpu` and start the modeler: it
    says "CPU (fatmap)" and looks the same.
12. **Precompiled shaders.** Run `scripts\compile_shaders_hlsl.ps1`, build
    with `--features precompiled-shaders`, run step 3 again.
13. **Numbers.** `cargo test --release -p rf-d3d12 --test modeler --
    --nocapture` and `--test views` print frame times. Compare with
    rf-vulkan on the same machine if it has Vulkan: the CPU side (build,
    record, submit) should be about the same.
14. **Mipmaps of render targets** (never run on Direct3D). In step 3 look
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

**State: written and type-checked on Linux, never run.** The code compiles
for `x86_64-pc-windows-msvc` (check and clippy are clean). The parts
without Win32 calls (key tables, UTF-16, clipboard data layouts, frame
pacing, popup placement) have unit tests that run on every OS. Everything
that calls Windows was never executed: the checklist at the end of this
page is the first real test.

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
   | `clang-cl` (with `llvm-lib`) | install LLVM and put it on `PATH` | preferred: finds Visual Studio by itself, full C11, works from any prompt |
   | `cl` (with `lib`) | start an "x64 Native Tools Command Prompt for VS" | needs Visual Studio 2019 version 16.8 or later for C11 |

   fatmap itself is tested with MSVC 19.5x and with clang.
3. **Build and run.**

   ```bat
   git submodule update --init
   cargo run --release -p modeler
   cargo run --release -p multiwindow
   cargo run --release -p rf-platform --example window
   ```

   The last one is the smallest test: one window, a moving gradient drawn
   on the CPU, and every input event printed.

If the build of `fatmap-sys` fails, the message shows the compiler's own
output. "failed to run the C compiler": neither `clang-cl` nor `cl` is on
`PATH`.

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
| CPU (fatmap, shown with GDI `SetDIBitsToDevice`) | always works |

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
| pointer lock | `Window::set_pointer_lock`: `ClipCursor` holds the cursor on one pixel (set again after a move or resize), no cursor is shown, and raw mouse input (`RegisterRawInputDevices`, `WM_INPUT`) gives the moves as `PointerDelta`; `WM_KILLFOCUS` ends it (`input.rs`) |
| dark mode | the title bar follows the system (`DWMWA_USE_IMMERSIVE_DARK_MODE`); `Platform::appearance()` has dark or light, the accent color, less motion and high contrast (`settings.rs`) |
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
gets no input method pre-edit; no pen and touch input (`WM_POINTER`); no
window icon.

### Manual test checklist

Run `cargo run --release -p rf-platform --example window` for the input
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
