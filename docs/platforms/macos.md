# macOS

This page is shared by the macOS platform layer (windows, input) and the
Metal renderer. Each has its own part.

## The platform layer (rf-platform)

The macOS platform layer is `crates/rf-platform/src/backend/macos/`. It talks
to AppKit through the Objective-C runtime with our own small helper crate
(`crates/rf-objc`): no crates from crates.io, no Objective-C source files.

**State: written on Linux, run and tested on a Mac by the user.** The code
compiles for `aarch64-apple-darwin` and `x86_64-apple-darwin` (`cargo check`
and clippy, no warnings) and runs on macOS. The test list at the end of this
page is what to repeat on a new Mac.

### Build and run

You need:

- macOS 11 or later (Apple silicon or Intel);
- the Xcode command line tools (`xcode-select --install`): they bring Apple
  clang, `ar`, the linker and the SDK;
- Rust 1.90 or later (`rustup`).

```sh
sh scripts/bootstrap.sh              # fatmap, the CPU renderer (C): for the tests and the feature cpu-renderer
cargo build --release                # everything

cargo run --release -p rf-platform --example platform_window   # raw window, prints every event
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

One helper crate, `crates/rf-objc`, holds everything about calling
Objective-C (typed `objc_msgSend`, classes made at run time, blocks,
`NSString`, reference counting). The platform layer, rf-metal, rf-services
and rf-http all use it; there is no second copy.

#### The renderer

`rf_app::Renderer` uses Metal on macOS (the next chapter). In a build with
the feature `cpu-renderer` (off by default), `RF_RENDERER=cpu` forces the
CPU renderer (fatmap), which is also the fallback when Metal does not
start. Without the feature, rf-app says that no GPU works.

The window's view hosts one layer. For CPU frames it is a plain `CALayer`
that shows a `CGImage` of each frame. The Metal renderer gets the view from
`Window::raw_handle()` (`RawHandle::AppKit { ns_view, ns_window }`) and puts
its own `CAMetalLayer` in that place (`-[NSView setLayer:]`). The platform
layer only keeps the layer's scale and gravity right, so it does not care
which of the two is there.

#### The C build

`fatmap-sys` compiles fatmap with `cc` (Apple clang) for the target CPU
(`-arch arm64` or `-arch x86_64`) and the deployment target
`MACOSX_DEPLOYMENT_TARGET` (default 11.0). NEON kernels are used on Apple
silicon, SSE2/AVX2/AVX-512 on Intel (picked at run time). Set `CC` and `AR`
to use other tools.

#### Checking from Linux

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/check-apple.sh           # cargo check for both targets
scripts/check-apple.sh clippy    # clippy for both targets
```

`RF_CHECK_ONLY=1` (set by the script) makes `fatmap-sys` skip the C build,
so no Apple compiler or SDK is needed. This checks types only.

### What is there

| Area | What works (by design) |
|---|---|
| App | Activation policy, Dock icon, a main menu: the app menu (About, Hide, Quit), Edit (Undo, Redo, Cut, Copy, Paste, Select All), Window (Minimize, Zoom, Enter Full Screen) |
| Windows | Create, title, resize, close button (`CloseRequested`), full screen (green button, Ctrl+Cmd+F), several windows, popups (child windows placed next to their anchor, kept on the screen) |
| Scale | `backingScaleFactor` as the scale of `Resized`; a new `Resized` when the window moves to a screen with another scale |
| Event loop | Blocks in `nextEventMatchingMask:untilDate:` (no work while idle); `Waker` from any thread; redraws paced by the screen's refresh rate |
| Mouse | All buttons, drag, enter and leave, cursors |
| Pointer lock | `Window::set_pointer_lock`: `CGAssociateMouseAndMouseCursorPosition` holds the cursor, `NSCursor hide` hides it, and the `deltaX`/`deltaY` of the mouse events come as `PointerDelta` (points, with the system's acceleration); ends when the window is no longer the key window |
| Scroll | Precise deltas from trackpads, line steps from wheels, `ScrollPhase` events for the start and end of a scroll and of its momentum, `Pinch` events |
| Keys | Key down, up and repeat; modifier keys; named keys by key code (the same on every layout); characters from the current layout; F1 to F20; Command is `logo` |
| Text | Through `NSTextInputClient`: dead keys, Option combinations, the emoji picker, input methods with pre-edit text and the candidate window at the caret |
| Clipboard | Text, HTML, PNG (TIFF from other apps is converted), file lists, and custom MIME types |
| Drag and drop | Files, links, text, HTML and images dropped on a window; dragging data out, with an icon |
| Appearance | `Platform::appearance()`: dark mode, accent colour, reduced motion, more contrast, reduce transparency (`@media (prefers-reduced-transparency: reduce)`); windows redraw when one changes |
| Subpixel | `Subpixel::None`: macOS draws text in gray levels |
| App requests | `Platform::set_app_handler`: files and links the user opens with the running app (`application:openURLs:`) and clicks on the Dock icon; `rf_app::wake_services` hands them to rf-services as `Event::Launch` and `Event::Reopen` |
| Autofill | rf-widgets' desktop store (feature `autofill`) shows kept values under a field with `autocomplete`; `Services::me_card` reads the user's contact card (`CNContactStore unifiedMeContactWithKeysToFetch:error:`, after the system asks for access; the `Info.plist` needs `NSContactsUsageDescription`): [autofill.md](../guide/autofill.md#the-macos-contact-card) |
| Logins and secrets | rf-services' `credentials::SystemStore`: the Keychain (the login keychain, or the data protection keychain with an access group; a program that is not signed works without one). The password picker (`Services::pick_password`, C `rfRequestPassword`): `ASAuthorizationController`, which needs a signed app with the Associated Domains entitlement. Secrets behind Touch ID (`Services::biometric`, C `rfBiometric`): Keychain items with a `biometryCurrentSet` access control in the data protection keychain, so a signed app. See [credentials.md](../guide/credentials.md) |
| Terminal | `rf-term`'s pty (the same calls as on Linux, with the macOS numbers); the shell is a login shell |

#### Keys and shortcuts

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

#### Input methods

While `Window::set_ime_allowed(true)` (a text field has focus), key presses
go through the text input system. Keys that the input method uses (to
compose, to move in the candidate list, to commit) are not sent as `Key`
events. While it is off, keys are plain keys and no composing happens (so
dead keys only work in text fields, which is what shortcuts want).

### Public API only, and the sandbox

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

### Frame pacing

The frame clock (`Window::request_frame`, see
[The frame clock](../guide/app-loop.md#the-frame-clock)) follows the
display with a `CADisplayLink` of the window's view
(`-[NSView displayLinkWithTarget:selector:]`, macOS 14 and later). Before
macOS 14, and with `RF_FRAME_CLOCK=timer`, a timer at the screen's
refresh rate stands in.

How it works:

- The link is added to the main run loop in `NSRunLoopCommonModes`: it
  fires while the loop waits in `wait_events` and while AppKit runs its own
  loops.
- Each callback ends the wait at once. It posts the wake event and stops
  the run loop (`CFRunLoopStop`). A posted event alone can stay in the
  queue until the next input event, and then the frame rate follows the
  mouse.
- While an animation runs, a frame that the app shows is also its request
  for the next display frame (the request comes first). So the next
  callback always finds a request, even when the app asks a little late.
- A callback that finds no request does not make the app idle at once.
  The link keeps running and the activity is held for a grace of three
  callbacks (at least 50 ms). A request that comes in that time is
  answered at once. Then the link pauses. An idle app has no wake-ups.
- While the app waits for a frame, the wait also has a deadline just
  after the link's next callback. The callback ends the wait by itself;
  the deadline is for the case that its wake-up comes late (then the frame
  event would wait for the callback after, and the app would draw at half
  the display rate). The log counts these waits.
- The link asks for the full rate of the screen: `preferredFrameRateRange`
  with the minimum 80 and the maximum and preferred rate the screen's
  `maximumFramesPerSecond` (120 on a ProMotion screen). On a 60 Hz screen
  all three are 60. Without this, a ProMotion screen can run the app at a
  lower rate and only go up while the mouse moves.
- While frames run, the app holds an activity
  (`-[NSProcessInfo beginActivityWithOptions:reason:]`, user initiated and
  latency critical, idle sleep still allowed). macOS then does not put it
  into App Nap or coalesce its timers. The activity ends when the app is
  idle.
- The Metal layer has the default three drawables and
  `displaySyncEnabled` on (off only with `RF_PRESENT_MODE=immediate`). The
  clock gives one frame per display frame, so `nextDrawable` does not wait.

`RF_MAX_FPS=n` caps the rate: the display link asks for at most `n`
frames per second, and the timer runs at most `n` times per second. Use it
to save power or to test a slower screen.

#### Logs for a frame rate problem

Run the app where you saw the problem (here `showcase`) with the log
on. Let an animation run for five seconds without touching the mouse,
then move the mouse for five seconds:

```sh
RF_PLATFORM_LOG=1 RF_SHOW_FPS=1 cargo run --release -p showcase 2>&1 | grep -E "display link|waits ended|activity|screen of|GPU presents|timer at"
```

The lines and what they say:

| line | what it says |
|---|---|
| `display link made (...), on the main run loop in NSRunLoopCommonModes` | the link exists (macOS 14 or later) |
| `no -[NSView displayLinkWithTarget:selector:] (before macOS 14): a timer at 120.0 Hz drives the frame clock` | the timer path is used |
| `window 1 is on a screen of 120 Hz` | the rate macOS gives for the screen |
| `display link frame rate range: minimum 80, maximum 120, preferred 120` | what the link asks for |
| `display link: 120.0 callbacks/s, 120.0 frames served/s (120 of 120 callbacks served a frame); 0 requests came after their callback; 0 frame events were not taken by the next callback; the link's interval 8.33 ms (120 Hz); ...` | once a second while the link runs: how often it really fires, how many of its callbacks gave the app a frame, how many requests came late (the grace answered them), and how many frame events still waited in the queue at the next callback (the app did not wake up in time) |
| `waits ended per second: 119 by the wake event (...), 0 by input or AppKit events, 0 by a timer or a stopped run loop, 0 by the deadline after a display link callback with a frame event waiting (...)` | why the loop woke up; the last number counts the wake-ups that came late |
| `activity begins` / `activity ends (idle)` | the App Nap activity around an animation |
| `[rf-app] window 1: 120 GPU presents/s, 0 took longer than 4 ms (...)` | slow presents: `nextDrawable` waited |

A good run shows about the screen's rate in callbacks/s and frames
served/s while the mouse is still, and "120 of 120 callbacks served a
frame". If the callbacks are at the screen's rate but half of them serve
a frame, look at the two counts after it: requests that came late, or
frame events that waited for the next callback (the loop did not wake up
for the link). The `activity begins` and `activity ends` lines come once
per animation, not once per frame.
If the callbacks themselves are low (60 or less on a 120 Hz screen) until
the mouse moves, macOS runs the link slowly: check the range line and Low
Power Mode (it caps the screen at 60 Hz).

### The app lifecycle

What macOS tells about the app's life (`rf_platform::Lifecycle`, see [the guide](../guide/app-lifecycle.md)):

| change | from |
|---|---|
| `Hidden`, `Shown` | `windowDidChangeOcclusionState:`: `-[NSWindow occlusionState]` without `NSWindowOcclusionStateVisible` (minimized, covered, on another Space) |
| `Freeze`, `Resume` | `NSWorkspaceWillSleepNotification` and `NSWorkspaceDidWakeNotification` |
| `QuitRequested` | `applicationShouldTerminate:` (Cmd+Q, Quit in the Dock, log out). The windows get `CloseRequested` too and the quit is cancelled, as before; with `Platform::set_prevent_quit(true)` it is cancelled also when no window is open. |
| `LowMemory`, `Online`, `Offline` | not sent yet (they need a dispatch source and the network framework) |

Maximize is the window's zoom (`zoom:`, `isZoomed`). `Platform::monitors` gives `+[NSScreen screens]`: the frame in points from the bottom left of the main screen (the units of `Window::position`), `localizedName` and `backingScaleFactor`; the first screen is the main one.

### Known limits

- **Live resize.** renderfi apps own their loop (`wait_events`). While the
  user drags a window edge or holds a menu open, AppKit runs its own inner
  loop and `wait_events` does not return until the mouse is released. The
  old frame stays anchored at the top-left corner (not stretched) and the
  app draws at the new size right after. Smooth redraw during the drag
  needs a redraw callback in the platform API; that is a later step.
- **No screen reader bridge yet.** `crates/rf-access/src/backend/macos.rs`
  is a stub with the plan for NSAccessibility.
- **No primary selection** (macOS has none): setting it does nothing,
  asking for it answers "empty". vterm's middle-click paste gives nothing.
- A drag out that is started without an icon shows no picture under the
  pointer.
- **Text fields in the modeler show boxes for Chinese, Japanese and
  Korean**: the bundled fonts have no such glyphs. vterm adds a system CJK
  font and shows them.
- **Pointer lock** only starts while the window is the key window and the
  pointer is over it (or a button is held from a press in it): the mouse
  events that carry the deltas come to the view only then. The deltas have
  the system's pointer acceleration; motion without it needs IOKit HID,
  which is not used.
- `Popup::grab` popups do not become the key window (the parent keeps its
  active look); they get the keys through the event loop.


### Network: kept connections and the cache

rf-http and rf-net keep one NSURLSession for the process, so connections are
used again, and they share one HTTP cache. This code is type-checked from Linux and never ran. Run the list
[What to test on each system](../guide/networking.md#what-to-test-on-each-system) on a Mac.
What is special here: `res.http_version` is always 0 (look at the server's
log for HTTP/2 or HTTP/3); the session's own cookies, URL cache and
password store must stay off (no `Cookie` header that rf-net did not set);
an event stream is one more task of the shared session and counts for the
6 connections per host.

### Manual test list

Run each with `RF_PLATFORM_LOG=1` the first time and keep the output when
something is wrong. Start with the `window` example (it uses no GPU), then
the modeler and vterm with `RF_RENDERER=cpu`, then without it (Metal). That
order tells a platform bug from a renderer bug.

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
- [ ] Pointer lock (the `window` example, key L, pointer over the window):
      the cursor goes away, `PointerDelta` events come and no
      `PointerMoved`, the gradient follows the mouse without end, also
      while a button is held. L again: the cursor is back at the same
      place and moves again.
- [ ] While locked, Cmd+Tab away: `PointerLockChanged { locked: false }`
      is printed, and the cursor is visible and free in the other app (one
      `unhide` for one `hide`: it must not stay hidden, and must not need
      two moves to show).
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
- [ ] Accessibility, Display: "Reduce motion", "Increase contrast" and
      "Reduce transparency" show up as `reduced_motion`, `high_contrast`
      and `reduced_transparency`; with the Liquid Glass skin the glass
      gets frostier (no bend at the rim) when "Reduce transparency" is on.

**Several windows and popups**

- [ ] `cargo run --release -p multiwindow`: both windows work; the popup
      menu opens next to its button, stays on the screen near the screen
      edge, closes on a click elsewhere and when you switch to another
      app; keys go to the open menu.

**Requests to the app** (needs a `.app` bundle with a URL scheme or a file
type in its `Info.plist`; see `rf_services::register`)

- [ ] Open a file of the app's type in the Finder while the app runs: the
      app gets `Event::Launch` with the `file://` URL. The same when the
      app was not running (the URL comes during the launch).
- [ ] `open myapp://something` in a terminal: `Event::Launch` with that URL.
- [ ] Click the Dock icon while the app runs: `Event::Reopen`.

**Other threads**

- [ ] vterm shows program output at once (`yes | head -100000`, `top`):
      the reader thread wakes the loop. After the output stops the CPU use
      goes back to 0 %.

When something fails, the most useful report is: which item, the macOS
version and Mac model, and the `RF_PLATFORM_LOG=1` output around it.

## The Metal renderer (rf-metal)

`crates/rf-metal` draws renderfi frames with Metal on macOS and iOS. It has
the same API as rf-vulkan (`rf_render::gpu::Renderer` and `RenderTargets`),
so rf-app, the modeler, vterm and the profiler use it without changes.
rf-app picks it on Apple systems: `rf_app::GpuRenderer` is `MetalRenderer`
there. `RF_RENDERER=cpu` forces the CPU renderer (fatmap; a build with
`cpu-renderer`).

**State: written on Linux, run and tested on a Mac by the user.** The code
compiles for `aarch64-apple-darwin` and `x86_64-apple-darwin` (with the tests,
clippy clean). The MSL shaders are compiled on the Mac: no Metal compiler
exists on Linux. The checklist below is what to repeat on a new Mac.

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
(the shared `crates/rf-objc`), with no crates; that is allowed, it is how
every Objective-C program calls methods.

### How it works

- **Memory is shared with the CPU** on Apple GPUs. The instance and clip
  tables are copied once, into the buffers the GPU reads. Atlas texels go
  from the CPU page into the texture with `replaceRegion` (no staging
  buffer). A picture is read back by a blit into a buffer the CPU reads
  (the same path as the pixels of render targets).
- **Frames in flight:** two. Before a frame reuses a slot it waits for the
  command buffer that used the slot before (`waitUntilCompleted`). That is
  what a fence does in Vulkan, and it needs no blocks.
- **Windows:** `MetalDevice::create_view_target(NSView*)` (through
  `renderer.device_mut()`) puts a new `CAMetalLayer` into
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
- **Shaders:** `shaders/msl/ui.metal` is made from the GLSL UI shaders by
  rf-shadergen (`cargo run -p rf-shadergen`; do not edit it). `mesh3d.metal`
  is still translated by hand from the GLSL, with the same functions. They
  are compiled when the renderer starts and kept per device.
  `scripts/compile_metal_shaders.sh` makes `.metallib` files on a Mac; when
  they exist, the next build puts them into the program and nothing is
  compiled at run time.
- **Profiler:** one zone per frame on the GPU lane (`gpu.frame`), on the
  CPU's clock. Zones per pass are not there yet (that needs
  `MTLCounterSampleBuffer`, also public API).
- **What the crate holds:** only the Metal calls. Batching, the atlas, clips, the
  rules of render targets, the mesh cache and the frame numbers are in
  `rf-render::gpu`, used by rf-vulkan and rf-d3d12 too. So are the steps of
  a frame: which slot it takes (`FrameRing`), its draw calls (`draws`),
  which atlas regions changed (`plan_uploads`; Metal copies them straight
  from the CPU page, with no staging buffer), and which render targets it
  fills and which need mipmaps (`TargetTable::fill_shown`). The tests are
  shared as well: `crates/rf-render/tests/gpu/`.
- **Mipmaps of render targets:** a target's texture has all mip levels. A
  frame that shows it smaller than it is asks Metal to make them
  (`generateMipmapsForTexture:` on a blit encoder) and reads it with a
  trilinear sampler.

### iOS

The same code. iOS differs in three small `#[cfg]` spots: the layer is added
to the `UIView` as a sublayer, the multisampled 3D images are memoryless,
and there is no vsync switch. It is **not tested and not even type-checked**
(the iOS standard library is not installed on the Linux machine). A
`.metallib` for iOS is made with `SDK=iphoneos scripts/compile_metal_shaders.sh`.

### Test checklist (on a Mac)

Needs: Rust, Xcode's command line tools (the C compiler for fatmap), and
`sh scripts/bootstrap.sh` (once, to clone fatmap; the tests use the CPU
renderer).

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
   The renderer's name should be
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

10. **What changed last and never ran on Metal.** In step 2 look at:
    - `a_target_shown_smaller_is_read_from_its_mipmaps` (`targets`):
      `out/gpu/target-mipmaps-metal.png` shows three even gray squares, no
      stripes. If the MSL does not compile here, suspect `gradient2d` and
      `mip_filter::linear` in `target_color` / `target_sampler`.
    - `mesh3d_matches_soft3d`: the orange slab (lighting with the normal
      matrix; `Push` is 128 bytes with `float4 normal[3]`).
    - `rounded_clips_keep_their_corners_through_rotation`,
      `a_large_image_shows_no_seam_inside_a_rotation`,
      `image_opacity_matches`,
      `images_shown_smaller_are_read_from_smaller_copies` and
      `lcd_text_stays_lcd_inside_a_move` (`compare`). The clip entry is 112
      bytes now (seven `float4`).
    - The frame loop itself moved onto the shared helpers (slots, draw
      calls, atlas uploads, target fills). Every test uses it, so a mistake
      shows at once: a wrong picture, or a validation message in step 3
      about a buffer that is still in use (the slot order) or about
      `generateMipmapsForTexture:` (the texture must have mip levels).

What is most likely to need a fix after the first run, most likely first:
the MSL (never compiled), then the picture's y direction in the UI or the
3D pass, then validation messages about a pass or a texture.
