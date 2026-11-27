# Slint bench apps

The seven scenarios from `../SCENARIOS.md`, written with Slint.

## Build and run

```sh
cargo build --release
BENCH_MODE=script BENCH_FRAMES=60 target/release/hello
```

There is one binary per scenario in `target/release/`: `hello`, `list`,
`form`, `dashboard`, `editor`, `cards` and `app`. So the binary size is the
size of one app.

This folder is its own Cargo project (it has an empty `[workspace]`
table). It is not part of the renderfi workspace.

## Versions and flags

- Slint 1.19.1 (see `Cargo.lock`).
- Backend: winit. Renderer: Skia on OpenGL (Cargo feature
  `renderer-skia-opengl`, renderer name `skia-opengl`). The app picks it
  in code with `slint::BackendSelector`. Skia is Slint's fastest GPU
  renderer. Set `SLINT_BACKEND` to use something else (the app then does
  not choose).
- Why not plain `skia`: in Slint 1.19 it uses Skia on wgpu on Linux. On
  the test machine (Hyprland, Wayland) that path never drew a frame, so
  the window stayed empty. Skia on OpenGL works.
- The Skia build downloads prebuilt Skia binaries from GitHub (done by
  the `skia-bindings` crate). No extra system tools are needed.
- Widget style: `fluent-dark`.
- The UI is in `ui/<scenario>.slint`. `build.rs` compiles each file with
  `slint-build` into its own Rust file.
- Release profile: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`,
  `strip = true`.

## How it measures

- `src/lib.rs` has the shared part: the `BENCH_*` variables, the three
  modes, the RFBENCH lines and the hash.
- `first_frame` and `frames` come from `Window::set_rendering_notifier`
  with `RenderingState::AfterRendering`. This runs after Slint has drawn
  the frame and just before the buffer swap.
- Script mode: after the first frame, a 500 ms single-shot `slint::Timer`
  starts the script. Each rendered frame applies the next step, then
  calls `request_redraw()`.
- Idle mode: one single-shot timer quits after `BENCH_IDLE_S`. Nothing
  else runs.
- No `work` line: Slint does not report the CPU time per frame.

## Known limits

- **Vsync cannot be turned off.** Slint always paces frames to the
  display. On Wayland it waits for the compositor's frame callback (through
  winit). On X11 it uses a timer at the monitor refresh rate. The OpenGL
  swap interval is fixed at 1. `vblank_mode=0` has no effect, so
  `env_vsync_off` is empty. `BENCH_VSYNC=0` gives the same numbers as
  `BENCH_VSYNC=1`. On a 240 Hz display most scenarios show 4.17 ms frames.
- `first_frame` is taken in the rendering notifier, after drawing and
  just before the buffer swap. The swap itself is not included.
- **Binary size.** Each binary is about 19 to 21 MB. Most of it is Skia.
  Slint's Skia renderer also compiles in its wgpu code, even when only
  OpenGL is used. There is no Cargo feature to leave it out.
- **editor**: Slint lays out the whole text again after each change. With
  9.4 MB of text this takes about 1.8 to 1.9 s per frame on the test
  machine, and the first frame takes about 4 s. So 600 frames take about
  19 minutes. Use a smaller `BENCH_FRAMES` for this scenario.
- **editor**: Slint has no public "insert at caret" call. The app sends a
  key event (`KeyPressed` and `KeyReleased` with the character) to its own
  window with `Window::dispatch_event`. This goes to the focused `TextEdit`,
  not to the desktop. With `BENCH_EDITOR_SET_TEXT=1` the app instead sets
  the whole text property again (a 9.4 MB string) and moves the caret. Both
  ways cost the same, because the layout is the slow part.
- **editor**: the caret is placed with `TextEdit.set-selection-offsets`.
  The monospace font is the window's `default-font-family: "monospace"`
  (`TextEdit` has no font-family property).
- **form**: the fluent `LineEdit` is taller than 24 px by default. The app
  forces it to 24 px. The error border is a `Rectangle` around the
  `LineEdit`, because `LineEdit` has no border-color property.
- **list**: the scroll offset is set through the `ListView`'s `content-y`
  property (the new name of `viewport-y`).
- **cards**: there is no translate transform in Slint, so cards move by
  setting `x` and `y` in the model (`VecModel::set_row_data`, 500 rows per
  frame). The cards are not in a layout, so this needs no layout pass.
- **dashboard**: each chart is a `Path` with an SVG `commands` string that
  Rust builds every frame (200 points). Slint parses the string again.
- **app**: the property inputs are plain `TextInput` elements in a
  `Rectangle`, not `LineEdit` widgets. The tree rows are a `for` in a
  `VerticalLayout` inside a `ScrollView`, so all 300 rows are real.
- No `work` line: Slint has no public per-frame CPU time.
- `BENCH_DEBUG=1` prints the rendering notifier states to stderr.
