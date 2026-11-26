# macOS

This page is shared by the macOS platform layer (windows, input) and the
Metal renderer. Each has its own part.

## The Metal renderer (rf-metal)

`crates/rf-metal` draws renderfi frames with Metal on macOS and iOS. It has
the same API as rf-vulkan (`rf_render::gpu::Renderer` and `RenderTargets`),
so rf-app, the modeler, vterm and the profiler use it without changes.
rf-app picks it on Apple systems: `rf_app::GpuRenderer` is `MetalRenderer`
there. `RF_RENDERER=cpu` forces the CPU renderer (fatmap).

**State: written and type-checked on Linux, never run.** The code compiles
for `aarch64-apple-darwin` and `x86_64-apple-darwin` (with the tests, clippy
clean). The MSL shaders were never compiled: no Metal compiler exists on
Linux. The checklist below is the first real test.

### Only public API

An app that uses rf-metal can go to the App Store. The crate uses only
documented, public API, on macOS and on iOS:

| framework or library | what is used |
|---|---|
| Metal | `MTLCreateSystemDefaultDevice`, devices, command queues and buffers, textures, render and blit encoders, pipeline and depth states, shader libraries |
| QuartzCore | `CAMetalLayer` (`nextDrawable`, `drawableSize`, `displaySyncEnabled`), `CACurrentMediaTime` |
| Foundation | `NSString`, `NSError`, `NSAutoreleasePool` |
| AppKit / UIKit | two public calls on the host's view: `setLayer:` and `setWantsLayer:` (macOS), or `layer` and `addSublayer:` (iOS) |
| CoreGraphics (macOS) | only linked, so a command line program gets a default Metal device (as the documentation of `MTLCreateSystemDefaultDevice` says) |
| libobjc | `objc_getClass`, `sel_registerName`, `objc_msgSend` |
| libSystem (libdispatch) | `dispatch_data_create`, `dispatch_release` (only with precompiled shaders) |

There are no selectors that start with an underscore, no private properties
of `MTL*` or `CA*` objects, no private frameworks and no IOKit. GPU times
for the profiler come from the command buffer's `GPUStartTime` and
`GPUEndTime`. Metal is called through the Objective-C runtime
(`crates/rf-metal/src/objc.rs`), with no crates; that is allowed, it is how
every Objective-C program calls methods.

### How it works

- **Memory is shared with the CPU** on Apple GPUs. The instance and clip
  tables are copied once, into the buffers the GPU reads. Atlas texels go
  from the CPU page into the texture with `replaceRegion` (no staging
  buffer). A picture is read back with one copy, from the texture into the
  `Surface`.
- **Frames in flight:** two. Before a frame reuses a slot it waits for the
  command buffer that used the slot before (`waitUntilCompleted`). That is
  what a fence does in Vulkan, and it needs no blocks.
- **Windows:** `create_view_target(NSView*)` puts a new `CAMetalLayer` into
  the view; `create_layer_target` takes a layer of the host. `present`
  gives the drawables the size of each frame in device pixels and the
  layer the scale, takes the next drawable as late as possible and shows it
  in step with the display.
- **Pipelines:** plain, with transforms, and LCD text (dual-source
  blending). macOS reports no stripe order, so apps never ask for LCD text
  there; the pipeline exists and the tests draw with it.
- **3D views:** 4x MSAA with a depth buffer, resolved into the target's
  texture. The multisampled images are kept per target size.
- **Custom renderers** get the `MTLDevice`, the frame's `MTLCommandBuffer`
  and the target's `MTLTexture` (`rf_metal::TargetPass`).
- **Shaders:** `shaders/msl/ui.metal` and `mesh3d.metal`, translated by hand
  from the GLSL with the same functions (the list is at the head of each
  file). They are compiled when the renderer starts and kept per device.
  `scripts/compile_metal_shaders.sh` makes `.metallib` files on a Mac; when
  they exist, the next build puts them into the program and nothing is
  compiled at run time.
- **Profiler:** one zone per frame on the GPU lane (`gpu.frame`), on the
  CPU's clock. Zones per pass are not there yet (that needs
  `MTLCounterSampleBuffer`, also public API).
- **What the crate holds:** only the Metal calls. Batching, the atlas, clips, the
  rules of render targets, the mesh cache and the frame numbers are in
  `rf-render::gpu`, used by rf-vulkan too. The tests are shared as well:
  `crates/rf-render/tests/gpu/`.

### iOS

The same code. iOS differs in three small `#[cfg]` spots: the layer is added
to the `UIView` as a sublayer, the multisampled 3D images are memoryless,
and there is no vsync switch. It is **not tested and not even type-checked**
(the iOS standard library is not installed on the Linux machine). A
`.metallib` for iOS is made with `SDK=iphoneos scripts/compile_metal_shaders.sh`.

### Test checklist (on a Mac)

Needs: Rust, Xcode's command line tools (the C compiler for fatmap), and
`git submodule update --init`.

1. **It builds and links.**
   `cargo build --release -p rf-metal --all-targets`
   The first thing that can fail is a link error for a framework.

2. **The GPU compare tests.** `cargo test --release -p rf-metal`
   These are the tests rf-vulkan runs on Linux, now against Metal:
   - `compare`: rectangles, gradients, borders, clips, text (gray and LCD),
     paths, shadows, images, transforms, nested lists; each picture is
     compared with fatmap's.
   - `targets`: UI drawn into a texture, the 3D pipeline against the CPU
     3D renderer, resize, idle frames.
   - `modeler` and `views`: the whole modeler, with 3D views, and timings.
   - `native`: native widgets and the node graph.
   - `timing`: the GPU lane of the profiler.
   - in `src/targets.rs`: a custom renderer with raw Metal objects.

   If the shaders do not compile, every test fails at once with the
   compiler's message ("newLibraryWithSource failed: ..."). Please send that
   message: line numbers are those of `shaders/msl/ui.metal` plus one line
   for the variants with a `#define`.

   When a picture differs, the test writes `out/gpu/<name>-metal.png`,
   `-fatmap.png` and `-diff.png`. `RF_GPU_KEEP=1` writes them for every
   test. Things to look for: a picture upside down (the y direction), red
   and blue swapped (the color order), text shifted by a pixel.
   `RF_METAL_FAST_MATH=0` compiles the shaders with exact math, to see if a
   small difference comes from fast math.

3. **Metal API validation.**
   `MTL_DEBUG_LAYER=1 cargo test -p rf-metal`
   (and once more with `MTL_SHADER_VALIDATION=1` added). Every message of
   the validation layer is a bug in rf-metal; the tests should pass with no
   message. The timing limits of `modeler` and `views` do not apply then.

4. **The modeler frame.** `cargo run --release -p modeler`
   (needs the macOS platform layer). The renderer's name should be
   "Metal on Apple M..."; compare with `RF_RENDERER=cpu cargo run ...`: the
   two windows should look the same. Resize the window: the picture follows
   without stretching or flicker. Minimize and restore.

5. **Retina.** On a Retina screen text and thin borders are sharp (one
   drawable pixel is one screen pixel), not blurry and not half size. Move
   the window to a non-Retina screen and back: the picture stays sharp and
   the right size on both.

6. **The 3D views.** In the modeler's views: the scene is upright, edges are
   smooth (4x MSAA), nearer faces hide farther ones, lit meshes show no
   back faces. Turn a view: it redraws; leave it: an idle frame fills no
   target. Compare with `RF_RENDERER=cpu`.

7. **The profiler.** Open it in an app (Ctrl+Shift+P where the app has it):
   there is a "GPU" lane with one `gpu.frame` zone per frame, placed after
   the CPU's `mtl.record` zone of the same frame.

8. **Precompiled shaders.** `scripts/compile_metal_shaders.sh`, then build
   and run the tests again: the same results, and the first frame comes
   sooner. Delete `shaders/msl/*.metallib` to go back.

9. **An Intel Mac, if there is one.** The offscreen texture is "managed"
   there and is synchronized before it is read; the tests cover that path.

What is most likely to need a fix after the first run, most likely first:
the MSL (never compiled), then the picture's y direction in the UI or the
3D pass, then validation messages about a pass or a texture.
