# Windows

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

## Build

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

### Checking Windows code on Linux or macOS

```sh
rustup target add x86_64-pc-windows-msvc
scripts/check_windows.sh            # cargo check of the platform, the apps and what is between
scripts/check_windows.sh clippy
```

The script sets `RF_CHECK_ONLY=1`: `fatmap-sys` then compiles no C code and
gives no library to link. That is only good for `cargo check` and
`cargo clippy`; a real build with it fails at link time.

## Renderers

`rf_app::Renderer::new` tries, in this order (`rf_app::RendererKind::order`):

| renderer | state |
|---|---|
| D3D12 (`rf-d3d12`) | being written; skipped until it is in `rf_app::Renderer` |
| Vulkan (`rf-vulkan`, through `vulkan-1.dll` of the GPU driver) | has a Win32 surface (`create_win32_target`); never run on Windows |
| CPU (fatmap, shown with GDI `SetDIBitsToDevice`) | always works |

`RF_RENDERER=cpu`, `vulkan` or `d3d12` picks one. Start with
`RF_RENDERER=cpu`: it only needs the platform layer to be right.

## The apps

- **modeler, multiwindow, nodegraph**: should run as on Linux.
- **vterm: does not work yet.** A terminal needs a pseudo console to run a
  shell in. On Windows that is ConPTY (`CreatePseudoConsole`, Windows 10
  version 1809), and `crates/rf-term/src/pty.rs` only has the Linux code;
  on other systems opening a terminal gives an error. The work: a
  `#[cfg(windows)]` part in `pty.rs` with `CreatePipe` for both directions,
  `CreatePseudoConsole`, `CreateProcessW` with the
  `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE` attribute, `ResizePseudoConsole`,
  and a reader thread that wakes the event loop like the Linux one.
- **Screen readers** (Narrator, NVDA): not yet. `crates/rf-access/src/
  backend/uia.rs` has the plan for the UI Automation backend.

## How it works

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

## Manual test checklist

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
- [ ] `Platform::appearance()` gives the right `scheme` and `accent`, and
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

**Keyboard**

- [ ] Letters, digits, punctuation, Shift and Caps Lock type the right
      text. Enter, Tab, Backspace, Delete, arrows, Home, End, Page Up and
      Down, Insert, Escape, F1 to F12 arrive as keys.
- [ ] Shortcuts: Ctrl+C, Ctrl+V, Ctrl+Z work and type no character.
- [ ] Key repeat: holding a key gives `repeat: true` events.
- [ ] The keypad with Num Lock on (digits) and off (arrows).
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
- [ ] Drag out of the app (multiwindow: a color swatch; vterm cannot run
      yet) into another program, and onto another window of the same app.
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
