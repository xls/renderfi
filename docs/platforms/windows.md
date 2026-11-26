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
| a sampler in each descriptor | one static linear sampler (s0), only used for render targets |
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

## The platform layer (rf-platform)

To be written by the Windows platform work.
