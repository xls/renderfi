# egui benchmark apps

The seven scenarios from [`../SCENARIOS.md`](../SCENARIOS.md), written
with egui and eframe. The GPU path is wgpu.

## Versions

- eframe and egui 0.37.0, wgpu 30.0.2, winit 0.30.13 (from crates.io,
  pinned in `Cargo.lock`).
- eframe features: `wgpu`, `default_fonts`, `wayland`, `x11`. Default
  features are off, so the glow (OpenGL) renderer is not built.

## Build

```sh
cargo build --release
```

This is its own Cargo project. It has an empty `[workspace]` table, so
it is not part of the renderfi workspace.

The release profile is the same as the renderfi `dist` profile:

```toml
[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
strip = true
```

Each scenario is its own binary, so the binary size is per app:
`target/release/hello`, `list`, `form`, `dashboard`, `editor`, `cards`
and `app`.

## Run

```sh
BENCH_MODE=script BENCH_FRAMES=60 target/release/hello
```

The apps read `BENCH_MODE`, `BENCH_FRAMES`, `BENCH_VSYNC` and
`BENCH_IDLE_S` as in `SCENARIOS.md`. The harness runs them through
`bench.json`.

## Code

- `src/lib.rs` is the shared part. It reads the environment, opens the
  1280 x 800 window, times the frames and prints the `RFBENCH` lines.
- `src/bin/<scenario>.rs` is one scenario. It only has the state, the
  script step and the UI.

## Known limits

- **update()**: in eframe 0.37 the per-frame call is `App::ui` (it
  was `App::update` before). This text says `update()` for it.
- **first_frame**: egui has no "frame presented" callback. The app
  prints `first_frame` at the start of the second `update()` call. At
  that time the first frame has been presented.
- **frames**: the time between the starts of two `update()` calls during
  the script. eframe calls `update()`, then paints and presents, then
  calls `update()` again, so this is the full frame time.
- **work**: the time spent inside `update()` only (building the UI and
  laying out text). The tessellation and the GPU paint that eframe does
  after `update()` are not in it.
- **vsync**: with `BENCH_VSYNC=0` the wgpu present mode is
  `AutoNoVsync`. With `BENCH_VSYNC=1` it is the eframe default
  (`AutoVsync`).
- **Wayland**: on a native Wayland session, winit waits for the
  compositor's frame callback before each redraw. So the frames follow
  the display rate even with `BENCH_VSYNC=0` (4.17 ms on a 240 Hz
  display). On X11, or on XWayland with `WAYLAND_DISPLAY=` (empty), the
  frames are not tied to the display. `bench.json` does not set this,
  so egui runs native Wayland like the other toolkits.
- **idle**: the app asks for no repaints. A side thread sleeps for
  `BENCH_IDLE_S` and then quits the process. egui itself can still ask
  for a few repaints just after start.
- **editor**: `TextEdit::multiline` lays out the whole text again when
  the text changes. With 100,000 lines this happens on every typed
  character. The scenario types by inserting into the `String` and by
  setting the caret through `TextEditState` (`CCursorRange`), which is
  how app code changes a `TextEdit`. The text is not wrapped.
- **cards**: egui has no transforms. The app computes the card
  positions each frame and paints them with the painter (`rect_filled`,
  a `Shadow` shape and text). This is how egui draws custom content.
- **form**: the error border is a `rect_stroke` painted over the
  `TextEdit`, because `TextEdit` has no border color setting.
- **window**: egui uses the system scale factor. The window is 1280 x
  800 logical pixels.
