# Device profiles

A GPU renderer picks a device profile when it is made: `low`, `normal` or `high`. The profile sets how much memory the renderer may use, and on `low` two more things. The code is `crates/rf-render/src/gpu/profile.rs`.

The three profiles draw the same UI pixels. A profile never makes text, shapes, pictures or blurs look different.

## Which profile a device gets

The renderer reads two numbers:

- **the memory of the GPU**: what Metal recommends as the working set (`recommendedMaxWorkingSetSize`, else the memory of the machine), the heaps of the Vulkan device, the budget of the Direct3D adapter. `Device::memory`.
- **the memory of the machine**: `MemTotal` on Linux and Android, `hw.memsize` on macOS and iOS, `GlobalMemoryStatusEx` on Windows. `rf_util::mem::system_memory`. A web page cannot ask.

| profile | when |
|---|---|
| `low` | the machine has less than 3.5 GB, or the GPU has less than 1 GB. A phone sold with "3 GB" reports about 2.8 GB, one with "4 GB" about 3.7 GB |
| `high` | the machine has 12 GB or more and the GPU has 4 GB or more |
| `normal` | all else, also when nothing is known (the web, a builder without a device) |

The memory class of Android (`ActivityManager.getMemoryClass`) and the thermal state of iOS are not read. The memory class needs a call into Java before the renderer is made; `MemTotal` gives the same split of devices. The thermal state changes while the app runs, and a profile is picked once: an app that follows it sets the cap of its frame clock (`FrameClock::set_max_fps`).

## What a profile sets

| knob | `low` | `normal` | `high` | option of `BuilderOptions` | variable |
|---|---|---|---|---|---|
| picture budget: the bytes of atlas pages pictures may take before the pages drawn least recently are used again | 1/32 of the GPU's memory, 32 to 96 MB (48 MB when not known) | 1/16, 64 to 512 MB (128 MB) | 1/8, 128 to 1024 MB (256 MB) | `picture_budget` | `RF_PICTURE_BUDGET_MB` |
| atlas budget: the bytes of atlas pages of glyphs and paths before they are dropped and drawn again | 24 MB | 64 MB | 128 MB | `atlas_budget` | `RF_ATLAS_BUDGET_MB` |
| layer budget: the bytes of textures that kept layers may hold | 48 MB | 256 MB | 512 MB | `layer_budget` | `RF_LAYER_BUDGET_MB` |
| image cache: the bytes of decoded pictures the UI keeps (see below) | 48 MB | 128 MB | 256 MB | none | `RF_IMAGE_BUDGET_MB` |
| samples of a 3D scene (`Scene3d::samples`) | 1 (no multisampling) | 4 | 4 | `scene_samples` | `RF_SCENE_SAMPLES` |
| most frames per second of animations (see below) | 60 | the display's | the display's | none | `RF_MAX_FPS` |
| picture density: the most device pixels per logical pixel of a large picture | the screen's | the screen's | the screen's | `picture_density` | `RF_PICTURE_DENSITY` |
| blur sigma: the largest standard deviation, in texels, of one pass of a blur | 4 | 4 | 4 | `blur_sigma` | `RF_BLUR_SIGMA` |

The atlas keeps its pixels a second time on the CPU, so a picture budget costs twice its bytes.

Who decides, the strongest first: the option of the app, the variable, the profile. `BuilderOptions::profile` and `RF_DEVICE_PROFILE` name the profile itself.

### The two numbers for the app

The renderer does not know the UI and the frame clock. It hands two numbers on:

- `image_cache_budget` is for the image cache of the UI. An app gives it to its UI when it has made the renderer: `ui.set_image_budget(settings.image_cache_budget)`. renderfi does not do that by itself (the default of the UI is 128 MB on every device).
- `max_frame_rate` is the cap of rf-app's frame clock for frames that only an animation asks for. Input is never held back. `AppWindow::open` sets it when neither `AppOptions::max_animation_fps` nor `RF_MAX_FPS` is set.

### The two knobs no profile turns

`picture_density` and `blur_sigma` change pixels, and they were measured before a profile got them (docs/perf-log.md, "Mobile GPU pass"):

- **`picture_density`**: at `2` on a screen with three pixels per pixel, a photo is kept with two thirds of its pixels (44% of the memory) and the GPU stretches it. The stretched picture is drawn by the shader for transforms, with filtering: the feed of photos took 141 and then 241 microseconds of GPU time a frame. It trades GPU time for memory, so it is for an app that is short of memory. Pictures of less than 256 x 256 device pixels are never made smaller.
- **`blur_sigma`**: at `2` a blur works on a picture halved once more. The passes of a blur are small already (a blur of 20 px on a phone works on a picture of 74 x 17 texels), and one more pass is added: the GPU time stayed the same on the GPU it was measured on.

Shadows have no knob. A box shadow is worked out per pixel by the fragment shader and its cost does not depend on the blur. What made it cheaper is that a shadow under its box is drawn only around the box.

## Reading the profile

- Rust: `GpuRenderer::device_profile()` gives the profile and `GpuRenderer::profile_settings()` the numbers in use (a `ProfileSettings`). With rf-app: `Renderer::profile_settings()`.
- `RF_RENDER_LOG=1` prints one line with the memory the renderer found and one with the profile and its numbers.
- A bare `Builder` and a `FrameCounter` have no device: they are `normal` unless the options or `RF_DEVICE_PROFILE` say otherwise. So tests that build frames without a renderer do not depend on the machine.

There is no C API call for the profile yet. Tests that make a real GPU renderer run with the profile of the machine: the budgets differ between machines, the pictures of a UI do not. On a `low` machine 3D scenes have no multisampling, so the tests that compare 3D scenes need `RF_DEVICE_PROFILE=normal` there.

## Tests

`crates/rf-render/src/gpu/profile_tests.rs`: which memory gives which profile, the numbers of each profile, the options of the app before the profile, and what `picture_density` and `blur_sigma` do to a frame.
