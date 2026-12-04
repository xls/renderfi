# Device profiles

A GPU renderer picks a device profile when it is made: `low`, `normal` or `high`. The profile sets how much memory the renderer may use, and on `low` two more things. The code is `crates/rf-render/src/gpu/profile.rs`.

The three profiles draw the same UI pixels. A profile never makes text, shapes, pictures or blurs look different.

## Which profile a device gets

The renderer reads two numbers:

- **the memory of the GPU**: what Metal recommends as the working set (`recommendedMaxWorkingSetSize`, else the memory of the machine), the heaps of the Vulkan device, the budget of the Direct3D adapter. `Device::memory`.
- **the memory of the machine**: `MemTotal` on Linux and Android, `hw.memsize` on macOS and iOS, `GlobalMemoryStatusEx` on Windows. `rf_util::mem::physical_memory`. A web page cannot ask.

| profile | when |
|---|---|
| `low` | the machine has less than 3.5 GB, or the GPU has less than 1 GB. A phone sold with "3 GB" reports about 2.8 GB, one with "4 GB" about 3.7 GB |
| `high` | the machine has 12 GB or more and the GPU has 4 GB or more |
| `normal` | all else, also when nothing is known (the web, a builder without a device) |

The memory class of Android (`ActivityManager.getMemoryClass`) and the thermal state of iOS are not read. The memory class needs a call into Java before the renderer is made; `MemTotal` gives the same split of devices. The thermal state changes while the app runs, and a profile is picked once: an app that follows it sets the cap of its frame clock (`FrameClock::set_max_fps`).

## What a profile sets

| knob | `low` | `normal` | `high` | option of `BuilderOptions` | variable |
|---|---|---|---|---|---|
| picture budget: the bytes of atlas pages pictures may take before the pages drawn least recently are used again | 1/32 of the GPU's memory, 32 to 96 MB (48 MB when not known), and at least six screens | 1/16, 64 to 512 MB (128 MB), and at least six screens | 1/8, 128 to 1024 MB (256 MB), and at least six screens | `picture_budget` | `RF_PICTURE_BUDGET_MB` |
| atlas budget: the bytes of atlas pages of glyphs and paths before they are dropped and drawn again | 40 MB | 64 MB | 128 MB | `atlas_budget` | `RF_ATLAS_BUDGET_MB` |
| layer budget: the bytes of textures that kept layers may hold | 48 MB | 256 MB | 512 MB | `layer_budget` | `RF_LAYER_BUDGET_MB` |
| samples of a 3D scene (`Scene3d::samples`) | 1 (no multisampling) | 4 | 4 | `scene_samples` | `RF_SCENE_SAMPLES` |
| most frames per second of animations (see below) | 60 | the display's | the display's | none | `RF_MAX_FPS` |
| picture density: the most device pixels per logical pixel of a large picture | the screen's | the screen's | the screen's | `picture_density` | `RF_PICTURE_DENSITY` |
| blur sigma: the largest standard deviation, in texels, of one pass of a blur | 4 | 4 | 4 | `blur_sigma` | `RF_BLUR_SIGMA` |
| the glass material (`material: liquid-glass`) | reduced: no dispersion, and its blur with a sigma of 2 at most | full | full | `glass_reduced` | `RF_GLASS_REDUCED` |

The atlas keeps its pixels a second time on the CPU, so a picture budget costs twice its bytes.

### What the two atlas budgets hold

**Pictures.**

- A page of pictures is 1024 x 1024 texels (4 MB). It has the atlas's page size only for a budget of more than 128 such pages.
- A large picture is cut into tiles of at most 510 x 254 pixels. So pictures of any size fill the pages with little waste. A photo as wide as a phone's screen (1179 x 663 device pixels) takes 3.5 MB.
- Over the budget, the page drawn least recently is cleared for new pictures. A page that this frame or the frame before drew from is never taken.
- "Six screens": the budget of a profile is at least six times the bytes of the frame's target (72 MB for 1179 x 2556 pixels). The pictures near the view need that room, and a page that is in use is never cleared. A budget that the app or the variable sets is taken as it is.
- A small picture in a large box is kept at its own size, and the GPU stretches it. This is for a picture shown at twice its size or more, in a box of more than 1 MB: the small stand-in in the box of a photo that loads.
- With a window, a picture of more than 1 MB is made over some frames. Each frame makes a row of tiles, 2 MB at most. A smaller copy is drawn in its place until it is whole. rf-app turns this on: it sets `BuilderOptions::upload_budget`.

**Glyphs and paths.**

- A draw call reads one page of coverage and one page of color. So the glyphs and paths of a screen belong in one page of each.
- A page of 2048 x 2048 that is full grows to 4096 x 4096 while the budget allows it (16 MB for coverage). A page of color sprites starts at 1024 x 1024 (4 MB).
- The 40 MB of `low` are three pages: coverage that grew, color, and sprites that live for one frame.
- Sometimes a second page is made after all. Then the glyphs and paths are started over, and a screen's text is in one page again.

docs/perf-log.md, section 17, has the numbers.

Who decides, the strongest first: the option of the app, the variable, the profile. `BuilderOptions::profile` and `RF_DEVICE_PROFILE` name the profile itself.

### The number for the frame clock, and the image cache

The renderer does not know the frame clock, so it hands one number on:

- `max_frame_rate` is the cap of rf-app's frame clock for frames that only an animation asks for. Input is never held back. `AppWindow::open` sets it when neither `AppOptions::max_animation_fps` nor `RF_MAX_FPS` is set.

The image cache of the UI (the decoded pictures) is not a knob of the profile. The UI picks that budget itself: 128 MiB on a desktop; on a phone 1/64 of the memory of the device, from 32 to 96 MiB (`crates/renderfi/src/image_cache.rs`). `Ui::set_image_budget` changes it.

### The two knobs no profile turns

`picture_density` and `blur_sigma` change pixels, and they were measured before a profile got them (docs/perf-log.md, "Mobile GPU pass"):

- **`picture_density`**: at `2` on a screen with three pixels per pixel, a photo is kept with two thirds of its pixels (44% of the memory) and the GPU stretches it. The stretched picture is drawn by the shader for transforms, with filtering: the feed of photos took 141 and then 241 microseconds of GPU time a frame. It trades GPU time for memory, so it is for an app that is short of memory. Pictures of less than 256 x 256 device pixels are never made smaller. `low` does not turn it on: the pictures near the view fit its budget without it (docs/perf-log.md, section 17).
- **`blur_sigma`**: at `2` a blur works on a picture halved once more. The passes of a blur are small already (a blur of 20 px on a phone works on a picture of 74 x 17 texels), and one more pass is added: the GPU time stayed the same on the GPU it was measured on.

Shadows have no knob. A box shadow is worked out per pixel by the fragment shader and its cost does not depend on the blur. What made it cheaper is that a shadow under its box is drawn only around the box.

## Reading the profile

- Rust: `GpuRenderer::device_profile()` gives the profile and `GpuRenderer::profile_settings()` the numbers in use (a `ProfileSettings`). With rf-app: `Renderer::profile_settings()`.
- `RF_RENDER_LOG=1` prints one line with the memory the renderer found and one with the profile and its numbers.
- A bare `Builder` and a `FrameCounter` have no device: they are `normal` unless the options or `RF_DEVICE_PROFILE` say otherwise. So tests that build frames without a renderer do not depend on the machine.

There is no C API call for the profile yet. Tests that make a real GPU renderer run with the profile of the machine: the budgets differ between machines, the pictures of a UI do not. On a `low` machine 3D scenes have no multisampling, so the tests that compare 3D scenes need `RF_DEVICE_PROFILE=normal` there.

## Tests

`crates/rf-render/src/gpu/profile_tests.rs`: which memory gives which profile, the numbers of each profile, the options of the app before the profile, and what `picture_density` and `blur_sigma` do to a frame.
