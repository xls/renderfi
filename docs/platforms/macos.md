# renderfi on macOS

The macOS platform layer is `crates/rf-platform/src/backend/macos/`. It talks
to AppKit through the Objective-C runtime with our own small helper crate
(`crates/rf-objc`): no crates from crates.io, no Objective-C source files.

**State: written and type-checked on Linux, not yet run on a Mac.** The code
compiles for `aarch64-apple-darwin` and `x86_64-apple-darwin` (`cargo check`
and clippy, no warnings), but nothing has been linked or started. Expect
first-run bugs. The test list at the end of this page is what needs a person
at a Mac.

## Build and run

You need:

- macOS 11 or later (Apple silicon or Intel);
- the Xcode command line tools (`xcode-select --install`): they bring Apple
  clang, `ar`, the linker and the SDK;
- Rust 1.90 or later (`rustup`).

```sh
git submodule update --init          # fatmap, the CPU rasterizer (C)
cargo build --release                # everything

cargo run --release -p rf-platform --example window   # raw window, prints every event
cargo run --release -p modeler                        # the modeler
cargo run --release -p vterm                          # the terminal, with your login shell
cargo test --release --workspace                      # the tests (headless; no windows)
```

Start with the `window` example: it prints each event, so a wrong key or a
missing event shows at once. `RF_PLATFORM_LOG=1` also prints what the
backend does (sizes and scales, key codes, input method text, appearance
changes).

Other switches (the same as on Linux): `RF_AUTOCLOSE_MS=3000` quits after
that time, `RF_PLATFORM=headless` runs without a window, `RF_VERBOSE=1`
prints frame times in the apps.

The apps run as bare binaries; no `.app` bundle is needed. The backend makes
the process a normal app (Dock icon, menu bar) by itself.

### The renderer

There is no Metal renderer yet (`crates/rf-metal` is being written). Until
it lands, macOS uses the **CPU renderer** (fatmap): `rf_app::Renderer`
picks it for AppKit windows in one place (`gpu_api` in
`crates/rf-app/src/lib.rs`), and that is where Metal plugs in. The window
already has what Metal needs: `Window::raw_handle()` gives
`RawHandle::AppKit { view, layer }`, where `layer` is a `CAMetalLayer` that
is the view's layer. The backend keeps its `contentsScale` and
`drawableSize` in step with the window. CPU frames go to a plain `CALayer`
on top of it, made on the first `present`.

The modeler's 3D views use the CPU 3D rasterizer on this path. It is slower
than the GPU path, most of all on a Retina screen.

### The C build

`fatmap-sys` compiles fatmap with `cc` (Apple clang) for the target CPU
(`-arch arm64` or `-arch x86_64`) and the deployment target
`MACOSX_DEPLOYMENT_TARGET` (default 11.0). NEON kernels are used on Apple
silicon, SSE2/AVX2/AVX-512 on Intel (picked at run time). Set `CC` and `AR`
to use other tools.

### Checking from Linux

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/check-apple.sh           # cargo check for both targets
scripts/check-apple.sh clippy    # clippy for both targets
```

`RF_CHECK_ONLY=1` (set by the script) makes `fatmap-sys` skip the C build,
so no Apple compiler or SDK is needed. This checks types only.

## What is there

| Area | What works (by design) |
|---|---|
| App | Activation policy, Dock icon, a main menu: the app menu (About, Hide, Quit), Edit (Undo, Redo, Cut, Copy, Paste, Select All), Window (Minimize, Zoom, Enter Full Screen) |
| Windows | Create, title, resize, close button (`CloseRequested`), full screen (green button, Ctrl+Cmd+F), several windows, popups (child windows placed next to their anchor, kept on the screen) |
| Scale | `backingScaleFactor` as the scale of `Resized`; a new `Resized` when the window moves to a screen with another scale |
| Event loop | Blocks in `nextEventMatchingMask:untilDate:` (no work while idle); `Waker` from any thread; redraws paced by the screen's refresh rate |
| Mouse | All buttons, drag, enter and leave, cursors |
| Scroll | Precise deltas from trackpads, line steps from wheels, `ScrollPhase` events for the start and end of a scroll and of its momentum, `Pinch` events |
| Keys | Key down, up and repeat; modifier keys; named keys by key code (the same on every layout); characters from the current layout; F1 to F20; Command is `logo` |
| Text | Through `NSTextInputClient`: dead keys, Option combinations, the emoji picker, input methods with pre-edit text and the candidate window at the caret |
| Clipboard | Text, HTML, PNG (TIFF from other apps is converted), file lists, and custom MIME types |
| Drag and drop | Files, links, text, HTML and images dropped on a window; dragging data out, with an icon |
| Appearance | `Platform::appearance()`: dark mode, accent colour, reduced motion, more contrast; windows redraw when one changes |
| Subpixel | `Subpixel::None`: macOS draws text in gray levels |
| Terminal | `rf-term`'s pty (the same calls as on Linux, with the macOS numbers); the shell is a login shell |

### Keys and shortcuts

- Command is `Modifiers::logo`. `Modifiers::command()` is the shortcut
  modifier of the OS: Command on macOS, Ctrl elsewhere. Apps use it for
  copy, paste and friends.
- The UI's own shortcuts are written with Ctrl (Ctrl+A, Ctrl+Z in text
  fields). `rf_app::map_mods` makes Command count as Ctrl for the UI on
  macOS, so Cmd+A and Cmd+Z work in text fields.
- Cmd+C, Cmd+V, Cmd+X, Cmd+A, Cmd+Z and Shift+Cmd+Z are items of the Edit
  menu. The menu takes them first and the view hands them to the app as
  normal key presses, so they also work when picked with the mouse.
- Cmd+Q asks every window to close (`CloseRequested`); the app decides.
- In vterm, Cmd+C copies the selection and Cmd+V pastes. Ctrl+C is still
  the interrupt key.

### Input methods

While `Window::set_ime_allowed(true)` (a text field has focus), key presses
go through the text input system. Keys that the input method uses (to
compose, to move in the candidate list, to commit) are not sent as `Key`
events. While it is off, keys are plain keys and no composing happens (so
dead keys only work in text fields, which is what shortcuts want).

## Public API only, and the sandbox

Apps for the Mac App Store must not use private API. This backend uses only
what is in Apple's public SDK headers:

- no selector or class that starts with an underscore;
- no CoreGraphics Services (`CGS*`), SkyLight or other private frameworks;
- no private defaults keys, no undocumented notifications (dark mode is
  read from `NSApp.effectiveAppearance` and followed with
  `viewDidChangeEffectiveAppearance`, not with the undocumented
  `AppleInterfaceThemeChangedNotification`);
- no method found by dumping classes.

The Objective-C runtime functions we call (`objc_msgSend`,
`objc_allocateClassPair`, `class_addMethod`, `sel_registerName` and so on)
are public (`<objc/runtime.h>`, `<objc/message.h>`).

Frameworks: AppKit, Foundation, QuartzCore, CoreGraphics, CoreFoundation,
Metal, libobjc. The list of the less common calls is at the top of
`crates/rf-platform/src/backend/macos/mod.rs`; keep it up to date when you
add one.

Two places had no public API on older systems, so they do less there:

- The diagonal resize cursors are public only since macOS 15
  (`+[NSCursor frameResizeCursorFromPosition:inDirections:]`). On older
  systems `ResizeNwse` and `ResizeNesw` show the arrow.
- There is no four-arrow "move" cursor; `Move` shows the open hand.

The platform layer is fine inside the App Sandbox with no extra
entitlements: it sends no Apple events, writes no files, and reads only the
pasteboard and what the user drops on the window. Things outside the
platform layer to know about when you ship a sandboxed app:

- `vterm` starts a shell on a pty. A sandboxed terminal can only reach what
  the sandbox allows; that is the app's choice, not the library's.
- `vterm --install-terminfo` writes to `~/.terminfo` (inside the container
  when sandboxed), and Ctrl+click on a link runs `/usr/bin/open`.

## Known limits

- **Live resize.** renderfi apps own their loop (`wait_events`). While the
  user drags a window edge or holds a menu open, AppKit runs its own inner
  loop and `wait_events` does not return until the mouse is released. The
  old frame stays anchored at the top-left corner (not stretched) and the
  app draws at the new size right after. Smooth redraw during the drag
  needs a redraw callback in the platform API; that is a later step.
- **No GPU renderer yet** (see above).
- **No screen reader bridge yet.** `crates/rf-access/src/backend/macos.rs`
  is a stub with the plan for NSAccessibility.
- **No primary selection** (macOS has none): setting it does nothing,
  asking for it answers "empty". vterm's middle-click paste gives nothing.
- A drag out that is started without an icon shows no picture under the
  pointer.
- **Text fields in the modeler show boxes for Chinese, Japanese and
  Korean**: the bundled fonts have no such glyphs. vterm adds a system CJK
  font and shows them.
- `Popup::grab` popups do not become the key window (the parent keeps its
  active look); they get the keys through the event loop.

## Manual test list

Run each with `RF_PLATFORM_LOG=1` the first time and keep the output when
something is wrong. Start with the `window` example, then the modeler and
vterm.

**First start**

- [ ] `cargo build --release` works with no linker errors or warnings.
- [ ] `cargo test --release --workspace` passes.
- [ ] The `window` example opens a window, comes to the front, and has a
      Dock icon and a menu bar with the app, Edit and Window menus.
- [ ] Moving the mouse prints `PointerMoved`; leaving the window prints
      `PointerLeft`; left, right and middle clicks print `PointerButton`.
- [ ] The modeler and vterm start and look right. With no input they use
      0 % CPU (Activity Monitor). (The `window` example animates all the
      time, so it does not.)

**Retina and several screens**

- [ ] On a Retina screen text is sharp (not blurry, not half size): the
      log shows scale 2.
- [ ] Drag the window to a screen with another scale (Retina to a normal
      external screen and back). The log shows a new size line; the content
      is redrawn sharp and at the right size on both.
- [ ] Change the screen's resolution ("More Space") while the app runs.
- [ ] Clicks land where the pointer is on both screens (y is not flipped,
      no offset).

**Window**

- [ ] Resize by every edge: after the mouse is released the content fits
      the window. (During the drag the old frame stays at the top-left
      corner; see "Known limits".)
- [ ] The green button and Ctrl+Cmd+F enter and leave full screen; the
      content fills the screen.
- [ ] Minimize (Cmd+M) and bring back: the content is there.
- [ ] The red button closes the app. Cmd+Q closes it too.
- [ ] The title is right.

**Keyboard**

- [ ] Letters, digits, arrows, Return, Tab, Escape, Backspace (the delete
      key), forward delete (fn+delete), Home/End/Page keys, F1 to F12 print
      the right `Key`.
- [ ] Shift, Control, Option and Command print `Key` press and release,
      left and right keys both.
- [ ] Holding a key repeats (`repeat: true`).
- [ ] Shift+1 prints `Char('1')` with `shift: true` and the text `!`.
- [ ] Cmd+C / Cmd+V / Cmd+X / Cmd+A / Cmd+Z in a text field of the modeler
      copy, paste, cut, select all and undo.
      The same from the Edit menu with the mouse.
- [ ] In vterm: typing works; Ctrl+C interrupts `sleep 100`; Cmd+C copies a
      selection; Cmd+V pastes; arrows and Tab completion work in the shell;
      `vim` and `htop` work.

**Dead keys and layouts**

- [ ] Add a non-US layout (German, French or "U.S. International - PC").
      In a text field or in vterm: a dead key then a letter gives one
      accented letter (´ then e gives é; ¨ then u gives ü). The dead key
      alone shows as marked text first.
- [ ] Option+e then e gives é on the US layout. Option+letter gives the
      special character of the layout.
- [ ] On a German layout the Z and Y keys print `Char('z')` and
      `Char('y')` as printed on the keys.
- [ ] The emoji picker (Ctrl+Cmd+Space, or fn+E) puts an emoji into a text
      field.

**Input method (Japanese)**

- [ ] Add "Japanese - Romaji". In vterm (it has CJK fonts) type `nihongo`:
      the pre-edit text shows at the caret and is underlined.
- [ ] Space opens the candidate window **next to the caret** (not at a
      screen corner). Arrows pick a candidate without moving the caret of
      the app.
- [ ] Return commits: the text is inserted once, and Return does not also
      make a new line.
- [ ] Escape cancels the pre-edit.
- [ ] Click elsewhere or switch apps while composing: the pre-edit goes
      away cleanly.
- [ ] The same in a text field of the modeler (the glyphs show as boxes
      there, but the flow must be the same).

**Mouse, scroll, gestures**

- [ ] Two-finger scroll on the trackpad is smooth, in the system's
      direction ("natural" on or off), and keeps going after the fingers
      lift (momentum). The log of the `window` example shows `ScrollPhase`
      begin and end.
- [ ] A mouse wheel scrolls by steps, in the right direction.
- [ ] Horizontal scroll works (two fingers sideways, or Shift+wheel).
- [ ] Pinch prints `Pinch` events.
- [ ] Cursors change in the modeler: the I-beam over text fields, resize
      cursors on dock splitters, the hand over buttons that have it.
- [ ] Dragging in the modeler (a dock tab, a number field, the timeline)
      keeps working when the pointer leaves the window, and ends cleanly
      when released outside.

**Clipboard**

- [ ] Copy text in the app, paste in TextEdit, and the other way round.
      Text with emoji and accents survives.
- [ ] Copy an image in Preview, paste where the app takes PNG (the
      `clipboard-data` part of the guide app).

**Drag and drop**

- [ ] Drop files from the Finder on vterm: their paths are typed, quoted.
- [ ] Drop text from TextEdit on vterm.
- [ ] Drop files on the modeler's outliner; drag a row out to the Finder or
      TextEdit.
- [ ] The pointer shows the copy badge only over places that take the drop.

**Dark mode and appearance**

- [ ] System Settings, Appearance: switch between Light and Dark while the
      `window` example runs with `RF_PLATFORM_LOG=1`. The log shows
      "appearance changed" with the right `dark` value each time.
- [ ] Change the accent colour: the log shows a new `accent`.
- [ ] Accessibility, Display: "Reduce motion" and "Increase contrast" show
      up as `reduced_motion` and `high_contrast`.

**Several windows and popups**

- [ ] `cargo run --release -p multiwindow`: both windows work; the popup
      menu opens next to its button, stays on the screen near the screen
      edge, closes on a click elsewhere and when you switch to another
      app; keys go to the open menu.

**Other threads**

- [ ] vterm shows program output at once (`yes | head -100000`, `top`):
      the reader thread wakes the loop. After the output stops the CPU use
      goes back to 0 %.

When something fails, the most useful report is: which item, the macOS
version and Mac model, and the `RF_PLATFORM_LOG=1` output around it.
