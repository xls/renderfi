# Flutter desktop

This folder holds the Flutter side of the benchmark: one Flutter app that
runs the seven scenarios of [../SCENARIOS.md](../SCENARIOS.md). It uses
only the Flutter SDK, with no packages from pub.dev.

```text
pubspec.yaml            package bench_flutter
bench.json              how the harness builds and runs it (../MANIFEST.md)
lib/main.dart           picks the scenario (first argument, else BENCH_SCENARIO)
lib/bench.dart          modes, timing, RFBENCH output, colors, the root app
lib/scenarios/*.dart    one file per scenario
```

The platform folders (`linux/`, `windows/`, `macos/`) are made by
`flutter create` and are not committed.

## Build and run (Linux)

1. Install Flutter stable (3.3x, Dart 3) and its Linux desktop needs
   (clang, cmake, ninja, pkg-config, GTK 3 headers). See
   <https://docs.flutter.dev/get-started/install/linux>. Then run
   `flutter doctor`.
2. Make the platform folder. It keeps `lib/` and `pubspec.yaml`. The
   project name must be given, because the folder name `flutter` is not
   a valid package name:

   ```sh
   cd bench/flutter
   flutter create --project-name bench_flutter --platforms=linux .
   rm -rf test   # the made test file refers to a MyApp class that does not exist
   ```

3. Edit `linux/runner/my_application.cc` (see "Window size" below).
4. Build:

   ```sh
   flutter build linux --release
   ```

   The app is `build/linux/x64/release/bundle/bench_flutter`. On an ARM
   machine the folder is `build/linux/arm64/...`; change the paths in
   `bench.json` then.
5. From the repository root:

   ```sh
   python3 bench/run.py --toolkit flutter
   ```

   To run one scenario by hand:
   `BENCH_MODE=script build/linux/x64/release/bundle/bench_flutter list`.

## Window size

Flutter has no window API without packages, so the size is set in the
runner that `flutter create` makes.

**Linux**, in `linux/runner/my_application.cc`, function
`my_application_activate`:

- Change `gtk_window_set_default_size(window, 1280, 720);` to
  `gtk_window_set_default_size(window, 1280, 800);`. This is the one line
  that matters.
- Optional, for a fair content size: set `use_header_bar = FALSE` (or
  remove the header bar block). On Wayland the runner uses a GTK header
  bar, and the header bar takes space from the 800 pixels.
- Optional: `gtk_window_set_resizable(window, FALSE);` after the size.
- Optional, title `bench <scenario>`: replace the `gtk_window_set_title`
  call with

  ```c
  const char* scenario = (self->dart_entrypoint_arguments != nullptr &&
                          self->dart_entrypoint_arguments[0] != nullptr)
                             ? self->dart_entrypoint_arguments[0]
                             : "hello";
  g_autofree gchar* title = g_strdup_printf("bench %s", scenario);
  gtk_window_set_title(window, title);
  ```

**Windows**, in `windows/runner/main.cpp`: change
`Win32Window::Size size(1280, 720);` to `Win32Window::Size size(1280, 800);`.
The title is the first argument of `window.Create(...)`. Note that this
size is the outer window, frame included.

**macOS**, in `macos/Runner/MainFlutterWindow.swift`, in `awakeFromNib`,
after `self.setFrame(windowFrame, display: true)` add
`self.setContentSize(NSSize(width: 1280, height: 800))`. macOS does not
pass command-line arguments to Dart, so the app reads `BENCH_SCENARIO`
(the harness always sets it).

## How it measures

- **first_frame**: `SchedulerBinding.addTimingsCallback` is set before
  `runApp`. The engine sends the first `FrameTiming` at once, right after
  the first frame is rasterized. The app prints that timing's
  `FramePhase.rasterFinishWallTime` (the raster finish of frame 1 on the
  wall clock, epoch ms). If that stamp is missing or more than 60 s from
  `DateTime.now()`, it prints `DateTime.now()` at the moment the first
  timing reaches Dart instead (raster finish plus the short hop from the
  raster thread to the UI thread). If no timing comes at all, a
  post-frame callback prints `DateTime.now()` 2 s after the first frame
  was built (this should not happen). On Linux the runner shows the
  window when the first frame is ready.
- **script**: 500 ms after first_frame, a `Ticker` starts. Each tick is
  one frame: tick `k` calls the scenario's step `k` (in the frame's begin
  phase, like an animation), which changes state with `setState`, a
  controller or a `ScrollController.jumpTo`. After `BENCH_FRAMES` ticks
  the ticker stops.
- **frames**: the intervals between the `rasterFinish` stamps of
  consecutive script frames, from `FrameTiming`. The engine sends timings
  in batches (about once a second in release builds), so the app waits
  up to 3 s after the script for all of them. The script frames are found
  by their `vsyncStart` stamp: it is close to the frame time stamp that
  each tick sees (same engine clock).
- **work**: `buildDuration + rasterDuration` of each script frame.
  `buildDuration` is the whole UI-thread frame (build, layout, paint).
  `rasterDuration` is the raster thread.
- **idle**: after first_frame nothing is started except one timer that
  quits after `BENCH_IDLE_S`.

## Versions to record

- `flutter --version` (Flutter, framework revision, engine revision, Dart).
- `flutter doctor -v` (clang, cmake, GTK).
- The GPU driver (`glxinfo -B` or `eglinfo`).
- The renderer that ran (below).

## Impeller on desktop

Impeller is Flutter's new renderer. It is the default on iOS and Android.
On Linux and Windows desktop, Flutter 3.3x still renders with Skia over
OpenGL by default; Impeller there is not the default. On macOS check the
release notes of your version: Impeller was opt-in there for a long time.
Write down which renderer ran. The app does not change the renderer.

## Known limits

- **Vsync cannot be turned off.** Flutter desktop always waits for the
  display. `BENCH_VSYNC` is read but has no effect, so `frames` cannot go
  below the display period (16.7 ms at 60 Hz). Compare `work` for
  throughput.
- **Window title** is the runner's fixed title unless you make the
  optional runner edit above. `MaterialApp.title` does not set the
  desktop window title.
- **Window size** needs the runner edit; there is no window API without
  packages.
- **Font**: Material's default font family on Linux is Roboto, which is
  not bundled; Flutter falls back to a system sans serif (for example
  DejaVu Sans or Cantarell). The size is 13 px. The editor asks for
  `monospace`, which fontconfig resolves.
- **form**: setting `controller.text` from code does not call
  `onChanged`, so the step calls the same handler by hand. Fields are not
  focused.
- **editor**: one `TextField` with 100,000 lines (about 9 MB of text) is
  very slow in Flutter. The whole text is one paragraph, laid out again on
  each change. Dart strings cannot change, so each typed character copies
  the whole text. The focused field also sends the whole text to the
  platform text input on each change. Expect slow start and slow frames;
  you may want a smaller `BENCH_FRAMES`. The caret line is scrolled into
  view by Flutter when the field gets focus (`autofocus`), a few frames
  after the first one, with a short scroll animation. The lines are
  shorter than the window, so no line wraps, but `TextField` has no
  "no wrap" switch.
- **editor idle**: the focused field blinks its caret, so Flutter draws
  a frame about every 500 ms in idle mode. That is Flutter's normal
  behaviour for a focused text field.
- **cards**: positions use W = 1280 and H = 800 as in the contract, not
  the real window size.
- **macOS** gets the scenario only from `BENCH_SCENARIO`; `bench.json`
  has Linux paths only.
