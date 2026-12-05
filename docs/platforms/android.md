# Android

The Android platform layer is `crates/rf-platform/src/backend/android/`. The
app is the NDK's `NativeActivity`: the program is a shared library that
exports `main` and `ANativeActivity_onCreate`, and rf-platform runs the
app's own `main` on a thread of its own. What native code cannot do on
Android (the keyboard on the screen, insets, the clipboard, haptics,
opening links, the document picker, immersive mode) is done by a small
Java activity, `crates/rf-platform/android/com/renderfi/RenderfiActivity.java`,
which native code calls through JNI written by hand (`crates/rf-jni`). No
crates from crates.io, no Gradle. The renderer is Vulkan
(`crates/rf-vulkan`, `VK_KHR_android_surface`).

**State (2026-12-02):**

- **Run in the emulator (API 35, arm64) and checked:** the product viewer
  (`web-3d`), the showcase and the modeler draw with Vulkan; taps, drags
  and two-finger pinches; the keyboard on the screen with its hints (the
  Search key, the number pad, no capitals); emoji; the safe area; turning
  the device; going to the home screen and back; immersive mode; sound
  (the mixer: 48 kHz, no xruns); the network (the REST client: its list,
  a detail and the WebSocket feed, over its local server).
- **Run on a phone (2026-12-03):** apps run on an Android phone. The list
  at the end of this page is what to try on a new one.

## Build and run

You need the Android SDK with the platform tools, the build tools, a
platform, the NDK, and for the emulator a system image and an AVD; a JDK
(for `javac`); and the Rust target:

```sh
rustup target add aarch64-linux-android
```

An AVD (an emulated phone) for `--sim`, once:

```sh
sdk=~/Library/Android/sdk          # (Linux: ~/Android/Sdk)
$sdk/cmdline-tools/latest/bin/sdkmanager "system-images;android-35;google_apis;arm64-v8a" emulator
$sdk/cmdline-tools/latest/bin/avdmanager create avd -n renderfi-api35 -k "system-images;android-35;google_apis;arm64-v8a" -d pixel_7
# the computer's keyboard types into the emulator (avdmanager turns it off)
sed -i.bak 's/^hw.keyboard=no$/hw.keyboard=yes/' ~/.android/avd/renderfi-api35.avd/config.ini
```

On an Intel computer use `x86_64` in the image's name, and `--abi x86_64`
with the build script.

`scripts/build_android.sh` builds any app of the workspace, makes the APK
(the manifest, the Java activity as `classes.dex`, the program as
`lib/arm64-v8a/lib<bin>.so`), signs it with the debug key, installs it and
starts it:

```sh
scripts/build_android.sh web-3d --sim --run          # in the emulator (started in a window when none runs)
scripts/build_android.sh web-3d --device --run       # on the phone connected over adb
RF_PLATFORM_LOG=1 scripts/build_android.sh modeler --sim --run --log   # and show what the app prints
```

On Windows use `scripts\build_android.cmd` (cmd.exe) or
`scripts\build_android.ps1` (PowerShell) with the same options and
variables. It uses the SDK's Windows tools (`ANDROID_HOME`, default
`%LOCALAPPDATA%\Android\Sdk`; the NDK's `windows-x86_64` clang), and needs
Python 3 and a JDK. It was written as a port of the shell script and has not
been run on a Windows machine yet.

- The name is a package, a binary or a package's folder (`web-3d`,
  `web_3d`, `examples/web_3d`), as cargo finds them; `--bin` picks a binary
  of a package with several.
- `--sim` uses the emulator that runs, else starts the AVD of
  `RF_ANDROID_AVD` (else the first one) in a window. `--headless` starts it
  without a window (agents, CI). An AVD runs once: a second emulator of the
  same AVD ends at once.
- `RF_*` variables of the shell are given to the app: the script puts them
  in the system property `debug.renderfi.env`, which rf-platform reads at
  the start (`RF_PLATFORM_LOG=1`, `RF_VERBOSE=1`, `RF_SHOW_FPS=1`, ...).
- What the app prints goes to logcat with the tag `renderfi` (`--log`
  shows it).
- The app's icon, in one of two ways (not both):
  - `RF_ANDROID_RES=path/to/res`: a res folder as Android Studio's Image
    Asset tool makes it: `mipmap-*/ic_launcher.png`,
    `ic_launcher_round.png` and `ic_launcher_foreground.png`,
    `mipmap-anydpi-v26/ic_launcher.xml` (the adaptive icon) and
    `values/ic_launcher_background.xml`. aapt2 compiles every file of the
    folder with the script's own resources. The manifest gets
    `android:icon="@mipmap/ic_launcher"`, and
    `android:roundIcon="@mipmap/ic_launcher_round"` when the folder has
    that resource. A folder with no `mipmap*/ic_launcher` is an error.
  - `RF_ANDROID_ICON=icon.png`: one square PNG of at least 192 x 192
    pixels. rf-image's `png_icon` example (the script builds it with cargo,
    so the result is the same on every computer) scales it to
    `ic_launcher.png` in `mipmap-mdpi` (48), `hdpi` (72), `xhdpi` (96),
    `xxhdpi` (144) and `xxxhdpi` (192). It makes no round and no adaptive
    icon; for those use `RF_ANDROID_RES`.

  Without them the app has the default icon of the system.
- `scripts/check_android.sh` type-checks and lints the Android code on any
  machine (no NDK needed).

## Starting an app

Android loads the program and calls `ANativeActivity_onCreate`.
rf-platform sends stdout and stderr to logcat, sets `HOME` to the app's
files folder and `XDG_CACHE_HOME` to its cache, reads `RF_*` variables
from `debug.renderfi.env`, and runs the program's `main` (found with
`dlsym`) on the thread `renderfi-app`. So every app runs as it is, with
`rf_app::run` or with a loop of its own. When the activity is made again
(the user opens the app again) it joins the same app thread: the app keeps
running and gets a new window surface.

## What is there

| Area | What works |
|---|---|
| Window | One window: the activity's, the whole screen. A second window and popup windows are refused, as on the web and on iOS; renderfi draws menus, selects, pickers and tooltips inside the window |
| Size and scale | The size of the activity's view, the screen's density; a turn of the device is a `Resized` with the new size (the swapchain's images stay upright and the system turns them) |
| Safe area | `Window::safe_area` from the window insets: the status bar, the navigation bar, the camera cutout (`env(safe-area-inset-*)`) |
| Full screen | `Window::set_fullscreen` and `WindowDesc::fullscreen` (C: `fullscreen` in `RfWindowCreateInfo`): immersive mode, the status bar and the navigation bar hide and a swipe from the edge shows them for a moment. Every sample opens this way on Android |
| Touch | Fingers as `Event::Pointer` (kind `Touch`, one id per finger), a stylus as `Pen`, a mouse as mouse events. Two fingers over a node with `on-pinch` pinch it (the modeler's 3D views zoom) |
| Keys | Hardware keys as `Event::Key` (`keycode::android_key`), with Shift, Control, Alt and Meta |
| Text | The keyboard on the screen while a field takes text: a hidden view with an `InputConnection` gives typed text, the composing text (the pre-edit: part of the field's text, its signal and `on-change` at once, as on the web), the end of the composing (`finishComposingText`, `Event::ImeFinish`: the word stays), deletes and the action key. When the field loses the focus or the app ends the composition, `Window::reset_ime` restarts the input, so the keyboard does not commit the word again |
| Keyboard hints | The field's `type`, `inputmode`, `enterkeyhint`, `autocapitalize`, `autocorrect`, `spellcheck` and `autocomplete` pick the input type, the action key, capitals, suggestions and a password field |
| Autofill | The fields of the form around the edited field that have an `autocomplete` field name ([what the form is](../guide/autofill.md#whole-forms-on-ios-android-and-the-web)) are the virtual children of the activity's text view (`onProvideAutofillVirtualStructure`), each with its autofill hint (`View.AUTOFILL_HINT_*`, else androidx's `HintConstants`: `postalCode`, `smsOTPCode`, `birthDateFull`...; [the table](../guide/autofill.md#the-field-names-on-ios-and-android)), its box, its text and its input type. The `AutofillManager` hears which child has the focus (`notifyViewEntered` with its box, `notifyViewExited`), each change of a text (`notifyValueChanged`), and the end of the form: `commit` when a sent form goes away or the app calls `Ui::finish_autofill(true)` (the service may offer to save), else `cancel`. A read-only field of the form (the user name on the password page of a sign-in in two steps, shown or not) is a child too, with its value and hint, not enabled and not focusable: the service reads it to save the user name with the password, and a fill that aims at it is dropped. What the service fills in (`View.autofill`) is typed into renderfi's fields. Which calls to make comes from `rf_platform::autofill` (no Android code, tested on Linux). The Rust side is type-checked; the Java side was not compiled on the machine that wrote it (no `javac` there), and **nothing of it ran on a phone or in the emulator yet**: see the list at the end (9 to 14) |
| Keyboard frame | `Window::keyboard_rect` from the IME inset (`env(keyboard-inset-*)`); `Window::keyboard_slide`: the time of the insets animation (`WindowInsetsAnimation`, in `onPrepare`) with `KEYBOARD_CURVE_ANDROID`. The focused field scrolls above the keyboard with the same slide ([keyboard](../guide/css.md#the-keyboard-on-the-screen)) |
| Device tilt | CSS `env(device-tilt-x)`, `env(device-tilt-y)` ([the device's tilt](../guide/css.md#the-devices-tilt)), `Platform::device_tilt`: the game rotation vector sensor (`TYPE_GAME_ROTATION_VECTOR`, the NDK's `ASensorManager`), about 30 readings a second on the app thread's looper, on the axes of the screen as the UI is shown (`Display.getRotation`, read again when the configuration changes). It runs only while a style reads the tilt and the activity is started. No permission. Not tried on a phone yet |
| Frame clock | `AChoreographer`, at the display's rate; it stops when the app is idle |
| Appearance | Dark mode from the configuration; a change redraws |
| Life cycle | Stop: `Hidden` and `Freeze`, the window surface goes (no GPU work); start: `Shown` and `Resume`, and the renderer draws into the new surface; `LowMemory`; focus |
| Clipboard | Text and HTML (`ClipboardManager`) |
| Haptics | `Platform::haptic` (C: `rfPlayHaptic`): `performHapticFeedback`; `Platform::prepare_haptic` does nothing (Android needs no preparing). A haptic at a set time (`HapticInfo::at`, C: `RfHapticInfo.delayNs`) waits in a `Handler` of the Java UI thread, which does not draw: about 1 ms exact. Not measured on a device yet |
| Fonts | The system's fonts in `/system/fonts` and `/product/fonts`; emoji from Noto Color Emoji (`CBDT`) |
| GPU | Vulkan; the CPU renderer with the `cpu-renderer` feature (`ANativeWindow_lock`). The renderer picks a [device profile](../device-profiles.md) from the memory of the Vulkan device and `MemTotal`: a phone with 3 GB or less is `low` (small budgets for pictures, glyphs and kept layers, 3D scenes without multisampling, animations at 60 frames a second at most). The attachments of a 3D scene that are never stored ask for lazily allocated memory |
| Sound | rf-audio's AAudio host (`libaaudio.so`, API 26 functions and the usage of API 28): one output and one input, the route the system picks; low latency, `f32`, the device's rate; AAudio's own real-time thread. An output's usage comes from `StreamConfig::category`: `MEDIA` by default, `ASSISTANCE_SONIFICATION` for `Ambient` (the sounds of a UI). When the device goes away (headphones out, Bluetooth) a watcher thread opens the stream again with the same format: `DevicesChanged` and `DefaultChanged`, else `StreamLost`. Recording needs `RECORD_AUDIO` (in the manifest); asking the user for it at run time is not done yet. `RF_AUDIO_LOG=1` shows what the host does |
| Network | rf-net (`fetch`, WebSockets, event streams) and rf-http's HTTPS through Java's stack (`com.renderfi.Net`, `HttpURLConnection`; a TCP connection made TLS, with the host name checked, for `wss://`): Android gives native code no TLS. The blocking calls run on rf-net's threads, attached to the VM and detached when they end. The manifest has `INTERNET` and `usesCleartextTraffic` (so `http://` works as on the other systems; take it out for an app that talks only HTTPS). Methods: GET, HEAD, POST, PUT, DELETE, PATCH, OPTIONS, TRACE. See [networking.md](../guide/networking.md) |
| Logins and secrets | rf-services' `credentials::SystemStore`: secrets sealed with an AES key of the Android Keystore, in files of the app's private folder (`Secrets.java`). The password picker (`Services::pick_password`, C `rfRequestPassword`): the platform's Credential Manager on Android 14 and later, androidx.credentials when it is in the APK (`--jar`). `--associated-domain` adds the app's website (Digital Asset Links). Secrets behind biometry (`Services::biometric`, C `rfBiometric`): a Keystore key pair that only `BiometricPrompt` unlocks (`Biometrics.java`, Android 11 and later). See [credentials.md](../guide/credentials.md) |
| Languages | The user's languages and regional format (`LocaleList`), read again when the configuration changes |
| Time zones | rf-intl's `TimeZone::local()` is the zone the user picked (the system property `persist.sys.timezone`, an IANA name such as `Europe/Berlin`); `TZ` comes first when it is set. The zone data is Android's packed `tzdata` file, read in the order of Android's C library: the tzdata module (`/apex/com.android.tzdata/etc/tz/tzdata`), then `/system/usr/share/zoneinfo/tzdata`; before Android 12 first the updates in `/data/misc/zoneinfo/current/tzdata`. A change of the zone shows at the next call |

## Profile and inspect from the desktop

The profiler and the inspector of the desktop (`rf-inspect-ui`, `rf-inspect`) work on an app on the phone or in the emulator.

**Over Wi-Fi the app dials the desktop tool**, and nothing is typed:

1. Build and install the app once with the feature: `scripts/build_android.sh showcase --device --features rf-app/remote-inspect`.
2. Put the phone and the computer on the same Wi-Fi.
3. Run `scripts/remote_android.sh --wifi --start com.renderfi.showcase`. It starts `rf-inspect-ui --listen` (port 47816), reads the address and the key that it prints, and starts the app with `RF_INSPECT=connect`, `RF_INSPECT_HOST` and `RF_INSPECT_KEY`. The window opens when the app has dialed in.
4. Keep the app in the foreground. When it cannot reach the computer, its banner says why (another key, nothing listens, no answer: a firewall on the computer).

`--reverse` in place of `--wifi` does the same over USB: `adb reverse tcp:47816 tcp:47816`, and the app dials `127.0.0.1:47816` of the phone, which is the computer. Windows: `scripts\remote_android.cmd`. The variables reach the app through the system properties `debug.renderfi.env` and `debug.renderfi.env2` (91 bytes each).

**Over USB the app can also listen** and the computer connect to it, with a pairing code:

```sh
# the app listens on its own 127.0.0.1:47815 (a release build needs the feature)
RF_INSPECT=remote scripts/build_android.sh showcase --device --run --features rf-app/remote-inspect
scripts/remote_android.sh --code            # adb forward, and the pairing code from the log
cargo run --release -p rf-inspect-ui -- --connect 127.0.0.1:47815 --profiler
```

The app shows the pairing code in a banner at the top. A debug build (`--profile dev`) has the listener; a release build, which the script makes, only with rf-app's feature `remote-inspect`. `RF_INSPECT=lan` listens on the Wi-Fi address (the manifest has `INTERNET`; the traffic is not encrypted). The inspector's picture of the app needs the `cpu-renderer` feature in the phone's build; the panel and the profiler work without it. See [Remote devices](../guide/inspecting.md#remote-devices). Not run on a phone yet.

## Not done yet

- **The render thread** (`AppOptions::render_thread`) does not follow a new
  window surface yet.
- **Screen readers** (TalkBack): the tree is not given to Android yet.
- **Runtime permissions** (recording, notifications on Android 13 and
  later): the manifest asks, the app does not ask the user yet.
- **Drag and drop** between apps, the system's text selection handles.
- The terminal (`rf-term`) and its shells.

## Check by hand (on a phone)

The network (kept connections, the cache): the list
[What to test on each system](../guide/networking.md#what-to-test-on-each-system).
The network code ran in the emulator before the shared connection layer
(`rf_http::stack`); after it, the Rust side was not type-checked (the
Android target was not there) and `Net.java` did not change. What is
special here: `HttpURLConnection` speaks HTTP/1.1 only, so
`res.http_version` is 11 and 30 requests at once open up to 30
connections; a connection is kept only when its body was read to the end
(`adb shell ss -t` shows whether 20 requests in a row use one); the disk
store of the cache needs the folder from `Context.getCacheDir()`
(`rf_http::cache::shared().set_disk`).

1. The product viewer (`web-3d`): the knot turns at the display's rate; a
   finger turns it; turn the phone: the layout follows, upright.
2. The showcase: the menu button opens the list of demos as a drawer (a
   swipe, a tap beside it, Back or a choice closes it); the list scrolls
   with a finger; the text demo shows emoji; the filter field shows a
   keyboard with a Search key.
3. A text field: `type="email"` shows `@`, `inputmode="numeric"` the number
   pad, a password field hides the text.
4. Dark mode in the quick settings: the app follows.
5. The home button and back: the app draws again.
6. The modeler: two fingers on a 3D view zoom; one finger turns it.
7. Immersive mode: no status bar; a swipe from the top shows it for a
   moment.
8. Haptics: `examples/haptics` has a button for each kind; each one feels
   different. In the emulator (no motor) `adb shell dumpsys vibrator_manager`
   lists what the app played. The device's tilt, in the same app: the blue
   card at the bottom leans with the phone, and the line under it shows
   the values. They start at 0 in the pose the phone has at the start. Tip
   the top edge toward you: x grows; turn the right edge away from you: y
   grows; in landscape the same holds for the screen's edges as you see
   them. Lay it still: the values stop. Home and back: they start at 0
   again. `adb shell dumpsys sensorservice` lists the game rotation vector
   as active only while the app is shown. In the emulator, the extended
   controls (Virtual sensors) turn the device.

Autofill (a form with `autocomplete="username"` and `current-password`
fields; an autofill service turned on in the system's settings, Google's
or a password manager's, with a login saved for the app):

9. `scripts/build_android.sh` builds: `RenderfiActivity.java` compiles
   (its autofill part was written without a compiler).
10. Tap the user name field: the keyboard comes up as before, and the
    service shows its login next to the field (or in the keyboard's bar).
    `adb shell dumpsys autofill` lists the virtual children with their
    hints and boxes.
11. Pick the login: both fields fill, `input:autofill` styles apply,
    `on-change` came for both.
12. Type a new login and send the form; the app takes the form away: the
    service offers to save it. Leave the form unsent: no offer.
13. A sign-in in two pages, the password page with a read-only user name
    field (`autocomplete="username"`, `readonly`, not shown): the service
    offers to save the password with that user name, and never changes the
    user name's text.
14. Everything else is as before the text view filled the window: taps and
    drags reach the app, the insets and the keyboard's box are right,
    immersive mode holds, TalkBack is not worse.

The word the keyboard composes (Gboard underlines it), in a field bound to
a signal with a Send button that is off while the field is empty (gap 614
of the Litty port; the showcase's `input/keyboard` field works too):

15. Type one word, do not press space: the word is in the field, and Send
    is on at once. Tap Send: the sent text has the word; the keyboard does
    not type it again into the next field you tap, and the word is not
    lost.
16. Type "Hello wor", tap Send: the text is "Hello wor". Type a word, tap
    elsewhere in the same field: the word stays, the next word goes where
    you tapped, nothing doubles.
17. Pick a suggestion from the keyboard's bar while a word is composed: the
    suggestion takes the word's place (no doubled word). Delete a composed
    word letter by letter: the field follows, empty at the end.
18. A Japanese or Chinese keyboard (Gboard): the kana show in the field,
    the conversion replaces them; Send in the middle keeps the kana.

### Secrets behind biometry (not run on a phone yet)

An app that calls `Services::biometric` (C: `rfBiometric`). The APK of
`scripts/build_android.sh` has the `USE_BIOMETRIC` permission and
`Biometrics.java`. Each step answers with `Event::Biometric` (C:
`RF_APP_EVENT_BIOMETRIC`) or `Event::Failed`. See
[credentials.md](../guide/credentials.md#sign-in-with-face-id). The Java
side was not compiled here (no JDK on the machine that wrote it): build an
APK first.

1. Status on a phone with a fingerprint enrolled: `Fingerprint`, `saved`
   false, no prompt. A phone with a strong face sensor too: `Strong`. No
   finger enrolled, or Android 10 and older: `None`.
2. Set, then status: `Saved` without a prompt; then `saved` true. The file
   is in `files/.rf-secrets-bio/` (`adb shell run-as <package> ls -R files`).
3. Get with a reason: `BiometricPrompt` shows the app's name and the
   reason; a finger gives `Secret` with the bytes of the set. The UI keeps
   drawing while the prompt shows.
4. Get, and Cancel (or back): `Cancelled`. A wrong finger: the prompt says
   so and stays. Five wrong fingers: `Failed` (locked out).
5. Enroll another finger in Settings, then status: `saved` false; get:
   `Missing`, and the file is gone. A new set works again.
6. Delete: `Deleted`; a second delete: `Missing`. A set, then the plain
   `SystemStore::delete` (C: `rfRemoveCredential`): a get gives `Missing`,
   and the key (`renderfi.biometric.*`) is gone.
7. A set replaces a plain secret of the same service and account
   (`SystemStore::set`), and the other way round.
8. In the emulator: Settings > Security > Fingerprint, then
   `adb -e emu finger touch 1` passes the prompt.
