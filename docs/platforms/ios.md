# iOS and iPadOS

The iOS platform layer is `crates/rf-platform/src/backend/ios/`. It talks to
UIKit through the Objective-C runtime with `crates/rf-objc`: no crates from
crates.io, no Objective-C source files, public API only. The renderer is
Metal (`crates/rf-metal`), sound is CoreAudio with an `AVAudioSession`
(`crates/rf-audio`, see [audio.md](../audio.md)).

**State (2026-12-02):**

- **Run on an iPhone by the user:** the product viewer (`web-3d`), the
  showcase and the modeler draw with Metal and take touches (the modeler
  after a fix in its own event routing).
- **Run in the simulator (iOS 27.1) and checked:** launching, the scene,
  the display link (60 frames per second there), the size, the scale and
  the safe area, emoji and other scripts through Core Text, the showcase's
  demos.
- **Compiled, tested headless, not yet seen on a device:** the keyboard
  hints (`Ui::text_input_hints` has tests; the keyboard on the screen does
  not), autofill of whole forms (the hidden text fields: the steps are
  tested headless, the UIKit calls are type-checked only; see
  [Autofill](#autofill-of-whole-forms)), haptics, the document picker and
  the other services, the clipboard,
  hardware keys, background and foreground, audio (RemoteIO and the
  session). The list at the end of this page is what to try.

## Build and run

You need a Mac with Xcode, and the Rust targets:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

`scripts/build_ios.sh` builds any app of the workspace, makes the `.app`
bundle with its `Info.plist`, signs it, installs it and starts it:

```sh
scripts/build_ios.sh web-3d --sim --run              # in a simulator (made and booted without a window)
scripts/build_ios.sh web-3d --device --run           # on the connected iPhone or iPad (unlock it first)
RF_PLATFORM_LOG=1 scripts/build_ios.sh modeler --device --run --log   # and show what the app prints
```

- The name is the package name (`showcase`, `modeler`, `web-3d`, `game-hud`,
  ...); `--bin` picks a binary of a package with several.
- A device build needs a development provisioning profile and its
  certificate. See [Signing for a device](#signing-for-a-device).
- `RF_*` variables of the shell are given to the app (`RF_PLATFORM_LOG=1`,
  `RF_VERBOSE=1`, `RF_SHOW_FPS=1`, ...). The lines of `RF_PLATFORM_LOG`
  also go to the system log, so the Console app and `log stream` show
  them without `--log` (for example "ios: autofill field 1 changed").
- `--plist extra.plist` adds keys to the Info.plist: usage texts
  (`NSMicrophoneUsageDescription` to record), `UIBackgroundModes` with
  `audio` to play in the background, URL schemes, fewer orientations.
- The app's icon: `RF_IOS_ICON=icon-1024.png` (a PNG of 1024 x 1024
  pixels). The script puts it in an asset catalog with the one 1024 icon
  (Xcode 14 and later) and compiles it with `actool` into the bundle:
  `Assets.car`, the smaller PNGs, and the `CFBundleIcons` and
  `CFBundleIconName` keys, which go into the Info.plist. Without `actool`
  it makes the PNGs of the home screen with `sips` (`AppIcon60x60@2x`,
  `@3x`, `AppIcon76x76@2x~ipad`, `AppIcon83.5x83.5@2x~ipad`) and writes
  `CFBundleIconFiles`; that is good for tests, but the App Store wants an
  asset catalog. The App Store also refuses an icon with an alpha channel:
  the script warns, and `RF_IOS_ICON_BACKGROUND=#ffffff` puts such an icon
  on white (or on another colour). rf-image's `png_icon` example checks the
  size and the alpha channel and does the flattening; the script builds it
  with cargo. Without `RF_IOS_ICON` the app has the blank icon of the
  system. Simulator and device builds both get the icon.
- Apps carry their files in the binary (rf-bundle, see
  [assets.md](../guide/assets.md#ship-a-single-binary)); the bundle needs
  nothing else. The Metal shaders are compiled at the start unless
  `shaders/msl` has `.metallib` files for iOS
  (`SDK=iphoneos scripts/compile_metal_shaders.sh`).
- `scripts/check-apple.sh` type-checks the iOS code (device and simulator)
  with the macOS code, on any machine.

The script writes this Info.plist (the parts that matter):

| key | why |
|---|---|
| `UIApplicationSceneManifest` with `RfSceneDelegate` | the scene life cycle, which new SDKs require; rf-platform makes the class at run time |
| `UILaunchScreen` | without it iOS shows the app in the size of an old iPhone |
| `CADisableMinimumFrameDurationOnPhone` | ProMotion: more than 60 frames per second on an iPhone |
| `UIApplicationSupportsIndirectInputEvents` | a mouse or a touchpad on an iPad comes as mouse events |
| `UISupportedInterfaceOrientations` | portrait and landscape (all four on an iPad) |

## Starting an app: `rf_platform::launch`

UIKit must own the start of the process: `UIApplicationMain` never
returns. renderfi apps own their loop. `rf_platform::launch(main)` joins
the two: it starts UIKit and runs `main` once the window scene is there,
from the main run loop. `wait_events` then runs the main run loop, where
UIKit delivers touches, keys, scene changes and display frames. On the
other systems `launch` just calls `main`.

- `rf_app::run` calls `launch` itself: an app made with it needs no change.
- An app with a loop of its own wraps its main code:
  `fn main() { rf_platform::launch(app_main) }` (see `apps/effects`).
  Without it `Platform::new` fails on iOS with an error that says so.
- When `main` returns, the process ends. An iOS app should not end its
  loop by itself.

## What is there

| Area | What works |
|---|---|
| Window | One window: the scene's, the whole screen. A second window and popup windows are refused, as on the web; renderfi draws menus, selects, pickers and tooltips inside the window |
| Size and scale | The view's size in points, the screen's scale; a turn of the device is a `Resized` with the new size. CSS `@media (orientation)` and `(aspect-ratio)` follow |
| Safe area | `Window::safe_area` from the view (`env(safe-area-inset-*)`): the notch, the round corners, the home bar |
| Touch | Fingers as `Event::Pointer` (kind `Touch`, one id per finger from down to up), the Apple Pencil as kind `Pen`. The UI makes taps into clicks and drags into scrolls (with the rubber band) or drags of the widget under them; two fingers over a node with `on-pinch` pinch it (the modeler's 3D views zoom) |
| Mouse, touchpad | On an iPad: buttons and moves as mouse events |
| Keys | Hardware keyboards: every key as `Event::Key` (the USB HID code; `keycode::hid_key`), with Shift, Control, Option and Command |
| Text | The keyboard on the screen while a field takes text (`UIKeyInput`): typed text, dictation, the suggestion bar; Return is Enter, delete is Backspace |
| Keyboard hints | The field's `type`, `inputmode`, `enterkeyhint`, `autocapitalize`, `autocorrect`, `spellcheck` and `autocomplete` pick the keyboard, the Return key's label, capitals, corrections, a secure field and autofill (passwords, one-time codes, the contact card, addresses, cards; see [Autofill](#autofill-of-whole-forms)): `autocomplete` becomes the field's `UITextContentType`, looked up by name, so the iOS 17 types (cards, birthdays) are nothing on an older iOS; every field name and its type is in [autofill.md](../guide/autofill.md#the-field-names-on-ios-and-android); see [app-loop.md](../guide/app-loop.md#input-methods-ime) |
| Keyboard frame | `Window::keyboard_rect`: the part the keyboard covers (CSS `env(keyboard-inset-*)`); `Window::keyboard_slide`: the time and curve of the keyboard notification (`UIKeyboardAnimationDurationUserInfoKey`, `UIKeyboardAnimationCurveUserInfoKey`; curve 7 is `KEYBOARD_CURVE_IOS`). The focused field scrolls above the keyboard with the same slide ([keyboard](../guide/css.md#the-keyboard-on-the-screen)) |
| Device tilt | CSS `env(device-tilt-x)`, `env(device-tilt-y)` ([the device's tilt](../guide/css.md#the-devices-tilt)), `Platform::device_tilt`: Core Motion's device attitude (`CMMotionManager`, `deviceMotion`, read 30 times a second by a run loop timer), on the axes of the screen as the UI is shown (`interfaceOrientation`). It runs only while a style reads the tilt and the app is in the foreground. It needs no Info.plist key and asks the user nothing: `NSMotionUsageDescription` is for motion activity and pedometer data (`CMMotionActivityManager`, `CMPedometer`), which renderfi does not read. Not tried on a device yet |
| Frame clock | `CADisplayLink`, at the screen's rate (120 Hz with ProMotion); it pauses when the app is idle |
| Appearance | Dark mode, the tint colour as the accent, reduced motion, more contrast (darker system colours), reduce transparency (`@media (prefers-reduced-transparency: reduce)`); a change redraws |
| Life cycle | Background: `Hidden` and `Freeze`, the window is not ready (no GPU work: iOS ends apps that use the GPU in the background); foreground: `Shown` and `Resume`; `LowMemory`; `QuitRequested`; focus |
| Clipboard | `UIPasteboard`: text, HTML, PNG and other MIME types (as their UTIs) |
| Links | URLs the app is opened with (its own schemes, files): `AppEvent::OpenUrls` |
| Haptics | `Platform::haptic` (C: `rfPlayHaptic`): `UIFeedbackGenerator`; `Platform::prepare_haptic` (C: `rfPrepareHaptic`) calls `prepare` on the generator of a kind ahead of time. A haptic at a set time (`HapticInfo::at`, C: `RfHapticInfo.delayNs`) is played by the app's loop, which wakes for it: about 1 ms exact while the loop waits, late by the rest of a frame's work when a frame is drawn at that time (UIKit plays haptics only on the main thread). Not measured on a device yet |
| Services (rf-services) | Open: the document picker (the files come as copies the app reads at once); folders: the picker, with access while the app runs; save: a path in the app's Documents folder (no save panel on iOS; the Files app shows the folder); opening URLs: `UIApplication`; sharing (`Services::share`, C `rfShare`): `UIActivityViewController`, on an iPad a popover from the middle of the view, with no arrow (the title is not shown); notifications: UserNotifications, as on macOS |
| Logins and secrets | rf-services' `credentials::SystemStore`: the Keychain (generic passwords, or internet passwords of a domain that Safari also fills). The password picker (`Services::pick_password`, C `rfRequestPassword`): `ASAuthorizationController` with a password request; `scripts/build_ios.sh --associated-domain` adds the `webcredentials:` entitlement. Secrets behind Face ID (`Services::biometric`, C `rfBiometric`): Keychain items with a `biometryCurrentSet` access control; `RF_IOS_FACE_ID` writes `NSFaceIDUsageDescription`. See [credentials.md](../guide/credentials.md) |
| Fonts | The system's fonts in `/System/Library/Fonts`. Emoji, and text no font that rf-text reads has, are drawn by Core Text (the cluster fallback, as the browser does on the web): the system's emoji font keeps its pictures in a format of Apple's own (`emjc`) |
| Full screen | `Window::set_fullscreen`: no status bar, the home bar fades, swipes from the edges go to the app first |
| GPU | Metal; the CPU renderer with the `cpu-renderer` feature. The renderer picks a [device profile](../device-profiles.md) from the working set Metal recommends and the memory of the device: an iPhone with 3 GB or less is `low` (small budgets for pictures, glyphs and kept layers, 3D scenes without multisampling, animations at 60 frames a second at most) |
| Sound | CoreAudio (RemoteIO) with an `AVAudioSession`, opened with the first stream. Its category comes from `StreamConfig::category`: `Playback` by default, `Ambient` for the sounds of a UI (they mix with the music of other apps, and the silent switch mutes them) |
| Time zones | rf-intl's `TimeZone::local()` is `NSTimeZone.localTimeZone` (an IANA name such as `Europe/Berlin`); `TZ` comes first when it is set. A zone is read from the zoneinfo files when the app can read them, else from the TZif data of `NSTimeZone` (`timeZoneWithName:`, `data`) |

## Autofill of whole forms

iOS shows saved logins, codes from Messages and Mail, and the contact
card above the keyboard only for a real text input view (`UITextField`,
`UITextView`, or a view with all of `UITextInput`), and it fills a login
in only when it sees a user name field and a password field in the
window. `RfView` is `UIKeyInput` only, and it is one view for every
field. So autofill has views of its own
(`crates/rf-platform/src/backend/ios/fields.rs`):

- While a field with an `autocomplete` field name (or a password field)
  is edited, the window has one hidden `UITextField` for each such field
  of its form ([what the form is](../guide/autofill.md#whole-forms-on-ios-android-and-the-web)),
  at the field's box, with its content type, secure entry, keyboard,
  Return key and text. They sit in a holder view with alpha 0.02, and
  their text, caret and background are clear: nothing of them is seen,
  and renderfi draws the field as before. Touches go to `RfView`
  (`hitTest:withEvent:`), so a tap places renderfi's caret.
- The text field of the edited field is the first responder. The user
  types into it, and after every change its text and selection go to the
  app (`Event::Autofill`, then `Input::Autofill`): renderfi's field
  shows the same text and caret, and sends `on-change`. What the app does
  to the text or the caret goes the other way. The other text fields are
  read at the same time, because iOS fills them in without the focus.
- A `UITextField` is a full `UITextInput`: in these fields marked text
  (Chinese, Japanese, Korean), autocorrection and dictation work as in any
  iOS app.
- While such a text field has the keyboard, it does the editing keys of a
  hardware keyboard itself (letters, arrows, delete, Command+C, V, X, A,
  Z). Only Tab, Escape, Enter and the function keys are still key events
  of the app.
- When a form that was sent goes away, or the app calls
  `Ui::finish_autofill(true)`, the text fields leave the window with their
  text: iOS then asks "Save password?" (it asks only when it saw a
  password, and the text changed). In every other case they are emptied
  first, so iOS asks nothing.
- A read-only field of the form (the user name on the password page of
  a sign-in in two steps, shown or not) has a hidden text field too, with
  its text and content type, so iOS pairs it with the password. It takes
  no touch and no keyboard (`userInteractionEnabled` is off), the delegate
  refuses every change, and a text iOS writes into it all the same is put
  back. The focus on such a field in renderfi leaves the keyboard with
  `RfView`.
- Fields with no iOS content type, text areas and fields with
  `inputmode="none"` have no hidden text field: `RfView` takes their text
  as before.
- iOS offers the logins of a web site only to an app with that site in
  its associated domains (`scripts/build_ios.sh --associated-domain`,
  [credentials.md](../guide/credentials.md)) and a provisioning profile
  that has the capability.

The steps (which text fields to make, move, fill and remove, and when)
come from `rf_platform::autofill::Sync`, which has no UIKit and is tested
on Linux; rf-app's test `tests/autofill.rs` runs the whole way on the
headless backend. The UIKit calls are type-checked (compiled in place of
the macOS backend for `aarch64-apple-darwin`): **nothing of this ran on a
device or in the simulator yet.** What to try is in the list at the end
of this page (10 to 17).

## Signing for a device

A device build is signed with a development provisioning profile. The
profile must fit the app: its bundle id (the same id, or a wildcard such as
`com.renderfi.*`, or `*`), the connected device, every capability the app
uses (Associated Domains for `--associated-domain`), and a certificate
whose key is in the keychain. It must not be expired. The script looks in
Xcode's folders (`~/Library/Developer/Xcode/UserData/Provisioning Profiles`
and `~/Library/MobileDevice/Provisioning Profiles`) and takes the profile
that fits best: the same id first, then the newest. It prints the profile
and the identity it used:

```text
== profile iOS Team Provisioning Profile: com.example.notes (8c1f0a2e-....mobileprovision)
== identity 3F2A... (Apple Development: Jane Doe (AB12CD34EF))
```

**When no profile fits, the script makes one (automatic signing).** An
Xcode project does this through Xcode's automatic signing; a renderfi app
has no Xcode project, so the script writes a small one for it in
`out/ios/signing/<bundle id>/`: one iOS app target with the app's bundle
id, the team, `CODE_SIGN_STYLE = Automatic`, `RF_IOS_MIN` as the oldest
iOS, and an entitlements file with exactly the entitlements the script
adds to the app (the `webcredentials:` domains of `--associated-domain`).
Then it builds that project once:

```sh
xcodebuild -project out/ios/signing/<bundle id>/Signing.xcodeproj -scheme Signing \
    -configuration Debug -destination id=<device UDID> \
    -allowProvisioningUpdates -allowProvisioningDeviceRegistration build CODE_SIGNING_ALLOWED=YES
```

Xcode registers the device with the team, adds the capabilities to the
app id, and puts a new development profile into its folder. The script
then searches again, takes that profile and signs the renderfi app with
it. The output of `xcodebuild` goes to
`out/ios/signing/<bundle id>/xcodebuild.log`; when it fails, the script
shows the end of the log and the usual causes.

What you do once:

- **An Apple account in Xcode**: Xcode > Settings > Accounts > +. A free
  account works for development (its profiles expire after 7 days; the
  script then makes a new one).
- **Developer Mode on the device**: Settings > Privacy & Security >
  Developer Mode, then restart the device.
- **Pair the device**: connect it with a cable, unlock it, and tap Trust.

The team comes from `RF_IOS_TEAM`, else from the "Apple Development"
certificate in the keychain (the OU of its subject), else from the
profiles in Xcode's folders. When there are several teams the script
lists them and asks for `RF_IOS_TEAM`. The team id is in Xcode > Settings
> Accounts. A bundle id that another team has registered cannot be used:
set `RF_IOS_BUNDLE_ID` to an id of your own.

| option or variable | what it does |
|---|---|
| `--auto-sign`, `RF_IOS_AUTO_SIGN=1` | make a new profile even when one fits |
| `--no-auto-sign`, `RF_IOS_AUTO_SIGN=0` | never make a profile: stop and say what the closest profiles lack |
| `RF_IOS_TEAM` | the team for automatic signing |
| `RF_IOS_PROFILE` | this profile and no search (what it lacks is a warning; no Associated Domains with `--associated-domain` stops the build) |
| `RF_IOS_SIGN` | this signing identity (its SHA-1 or its name) |
| `RF_IOS_DEVICE` | the device (its UDID or name); default: the first paired iPhone or iPad |
| `RF_IOS_BUNDLE_ID` | the bundle id (default `com.renderfi.<bin>`) |

When no profile fits and automatic signing is off or fails, the script
lists the closest profiles, ranked by how little they lack, and what each
one lacks:

```text
build_ios: no development profile fits net.example.notes with the device Jane's iPhone and the Associated Domains capability.
The closest ones, and what each lacks:
  net.example.notes development profile cff380d9 (Notes dev): does not list this device (Jane's iPhone)
  net.example.* development profile 4b1e2a90 (Team wildcard): wildcard, cannot have Associated Domains
  net.example.notes profile a07c33d1 (Notes Store): a Store (distribution) profile, not a development one; does not list this device (Jane's iPhone)
```

Other reasons it gives: `expired <date>`, `no Associated Domains
capability`, `its certificate is not in the keychain`, `of the team <id>,
not <id> (RF_IOS_TEAM)`. The device is found with `xcrun devicectl list
devices`; the profile must list its UDID (a device build without a
connected device does not check the device).

`scripts/ios/signing.py` reads the profiles, picks one, explains the near
misses and writes the Xcode project. `scripts/tests/build_ios_signing.sh`
tests all of it on any system with fake Mac tools (a fake `xcodebuild`
"downloads" a profile). **The real `xcodebuild` step has not been run on
a Mac yet.**

## Profile and inspect from the desktop

The profiler and the inspector of the desktop (`rf-inspect-ui`, `rf-inspect`) work on an app on the device.

**Over Wi-Fi the app dials the desktop tool**, and nothing is typed:

1. Build and install the app with `RF_INSPECT=connect` in the environment, so that `build_ios.sh` writes `NSLocalNetworkUsageDescription` into the `Info.plist`: `RF_INSPECT=connect scripts/build_ios.sh showcase --device --features rf-app/remote-inspect`.
2. Put the iPhone and the Mac on the same Wi-Fi.
3. Run `scripts/remote_ios.sh --wifi --start com.renderfi.showcase`. It starts `rf-inspect-ui --listen` (port 47816), reads the address and the key that it prints, and starts the app with `RF_INSPECT=connect`, `RF_INSPECT_HOST` and `RF_INSPECT_KEY` (`xcrun devicectl`). The window opens when the app has dialed in.
4. The first time, iOS asks whether the app may use the local network: allow it (Settings > Privacy & Security > Local Network). macOS asks once whether `rf-inspect-ui` may take incoming connections: allow it too. The app dials again by itself.
5. Keep the app in the foreground and the phone unlocked. When it cannot reach the Mac, its banner says why.

In the simulator `scripts/remote_ios.sh --wifi --sim --start <bundle id>` makes the app dial `127.0.0.1`.

**Over USB the app listens** and the Mac connects to it through `iproxy`, with a pairing code:

```sh
# the app listens on its own 127.0.0.1:47815 (a release build needs the feature)
RF_INSPECT=remote scripts/build_ios.sh showcase --device --run --features rf-app/remote-inspect
scripts/remote_ios.sh --code                # iproxy 47815:47815 and the pairing code (brew install libimobiledevice)
cargo run --release -p rf-inspect-ui -- --connect 127.0.0.1:47815 --profiler
```

The app shows the pairing code in a banner at the top of its screen, below the status bar, and writes it to the device log, where `scripts/remote_ios.sh --code` finds it. Keep the app in the foreground and the phone unlocked: iOS suspends an app in the background, and then nothing answers on the port. In the simulator no forward is needed: connect to `127.0.0.1:47815`. A debug build (`--profile dev`) has the listener; a release build, which the script makes, only with rf-app's feature `remote-inspect`. `RF_INSPECT=lan` listens on the Wi-Fi address: iOS asks the user for the local network permission, and `build_ios.sh` writes `NSLocalNetworkUsageDescription` into the `Info.plist` when `RF_INSPECT` has `lan` at build time (the traffic is not encrypted). The inspector's picture of the app needs the `cpu-renderer` feature in the device's build; the panel and the profiler work without it. See [Remote devices](../guide/inspecting.md#remote-devices). Not run on a device yet.

## Not done yet

- **Input methods with marked text** (Chinese, Japanese, Korean
  composition) and the system's text editing around the caret (autocorrect
  that replaces a word) in fields without an `autocomplete` field name:
  `RfView` itself is still `UIKeyInput`, which gives typed text only. The
  fields that autofill serves have them, through their hidden
  `UITextField` ([Autofill](#autofill-of-whole-forms)). The way to the rest:
  `UITextInput` on `RfView` (positions, ranges, marked text and the
  caret's box from renderfi's field), or a hidden text field for every
  field.
- **The loupe, the selection handles and the edit menu** of iOS in any
  field: touches go to renderfi, which draws its own caret and selection.
- **The yellow box of a strong password** that iOS suggests in a
  `new-password` field: the hidden text field is not seen, so only the
  bar above the keyboard shows the suggestion.
- **Key repeat** of hardware keys: a held arrow key moves once.
- **Drag and drop** between apps, a cursor on an iPad, `UIMenu` and the
  context menu of the system.
- **Orientation lock** from the app (`screen.orientation.lock()`): the
  Info.plist says the orientations.
- **Screen readers** (VoiceOver): the tree is not given to UIKit yet.
- **Overlay scroll bars** that show only while scrolling; `dvh`, `svh` and
  `lvh` are all `vh`.
- The terminal (`rf-term`): iOS has no pseudo terminal.

## Check by hand (on a device)

The network (kept connections, HTTP/2, the cache): the list
[What to test on each system](../guide/networking.md#what-to-test-on-each-system),
with the notes for NSURLSession in [macos.md](macos.md#network-kept-connections-and-the-cache).
On iOS also: the disk store of the cache is in the app's container
(`Library/Caches/<app>/http-cache`), and iOS may empty it when the device
is short of room; go from Wi-Fi to the phone network between two requests:
the next request must work (a kept connection that died is made again).

1. The product viewer (`web-3d`): the knot turns at the screen's rate; a
   finger turns it; the panel's buttons work; turn the device: the layout
   follows, the panel stays inside the safe area.
2. The showcase: on a phone the list of demos is a drawer: the menu
   button at the top left opens it, a swipe to the left, a tap beside it or
   a choice closes it; the header and the drawer keep out of the notch and
   the home bar. The list scrolls with a finger and bounces at its ends;
   the text demo shows emoji (flags, skin tones, 👩‍💻); the Code button
   shows the CSS and markup as a sheet (on an iPad, as a pane whose bar
   drags).
3. A text field: the keyboard comes up; `type="email"` shows `@`,
   `inputmode="numeric"` the number pad, `enterkeyhint="send"` a Send key;
   a password field hides the text and offers a saved password.
4. Dark mode in Control Centre: the app follows at once.
5. Go to the home screen and back: the app draws again, no crash (the GPU
   in the background ends an app).
6. A Bluetooth keyboard: arrows, Command+C and Command+V in a field.
7. `examples/mixer`: sound from the speaker; a phone call stops it
   (`StreamLost`).
8. Haptics: `examples/haptics` (`scripts/build_ios.sh haptics --device --run`)
   has a button for each kind; each one feels different. The device's
   tilt, in the same app: the blue card at the bottom leans with the
   device, and the line under it shows the values. Hold the phone as you
   like and start the app: the values start at 0. Tip the top edge
   toward you: x grows; turn the right edge away from you: y grows. Turn
   the phone to landscape: the same holds for the edges of the screen as
   you see it. Lay it still: the values stop (the app draws nothing).
   Lock the phone and unlock it: the values start at 0 again. With
   Settings > Accessibility > Motion > Reduce Motion on, they stay 0. No
   prompt shows.
9. The modeler: File > Open shows the document picker, a chosen glTF
   file loads; Save writes into the app's folder, which the Files app shows.

Autofill (a form with `autocomplete="username"`, `current-password` and
`one-time-code` fields, for example the port's probe
`600-ios-autofill-text-input.rfml`; the app built with
`--associated-domain` for a site that has a saved password on the phone):

10. Tap the user name field: the keyboard comes up once (no flicker), the
    bar above it shows the saved login or the key button. Nothing of the
    hidden text fields is seen: no second caret, no second text, also in
    dark mode.
11. Pick the login: both fields fill, renderfi's fields show the text (the
    password as dots), `input:autofill` styles apply, `on-change` came for
    both.
12. Type in the field, delete, move the caret with a tap and with the
    space bar's trackpad, select all with a hardware keyboard (Command+A)
    and type: renderfi's field shows the same text and caret each time.
    No letter comes twice, none is lost when typing fast.
13. Return in the password field sends the form. Tab on a hardware
    keyboard moves to the next field; Escape reaches the app.
14. A code sent by SMS: the bar offers it in the `one-time-code` field; a
    pick fills it, and `max-length` holds.
15. Sign in with a new password, and let the app take the form away: iOS
    asks "Save password?" with the user name. Leave the form without
    sending it: iOS does not ask.
16. A field without `autocomplete` after one with it: the keyboard stays
    up while the focus moves, typing works in both, and a Japanese
    keyboard composes in the field with `autocomplete`: the marked text is
    in renderfi's field (and its signal) at once; a tap on a button keeps
    it, and the button's action sees it.
17. A sign-in in two pages, the password page with a read-only user name
    field (`autocomplete="username"`, `readonly`, not shown): the bar
    offers the login of that user name; after a sign-in with a new
    password "Save password?" names the user name; the user name's text
    never changes.

### Secrets behind Face ID (not run on a device yet)

Build an app that calls `Services::biometric` (C: `rfBiometric`) with
`RF_IOS_FACE_ID="… uses Face ID to sign you in."`, so the `Info.plist` has
`NSFaceIDUsageDescription`. Each step answers with `Event::Biometric` (C:
`RF_APP_EVENT_BIOMETRIC`) or `Event::Failed`. See
[credentials.md](../guide/credentials.md#sign-in-with-face-id).

1. Status on an iPhone with Face ID set up: `FaceId`, `saved` false, and
   no prompt. On an iPhone with Touch ID: `TouchId`. With no face or
   finger enrolled: `None`.
2. Set, then status: `Saved` without a prompt; then `saved` true.
3. Get with a reason: iOS asks the first time for the Face ID permission
   (the `RF_IOS_FACE_ID` text), then shows Face ID with the reason. A look
   gives `Secret` with the bytes of the set. The UI keeps drawing while
   the prompt shows (it runs on a worker thread).
4. Get, and Cancel on the prompt (or look away until the passcode button
   shows, then Cancel): `Cancelled`.
5. Get after the Face ID permission was turned off in Settings: `Failed`
   with the Keychain's text.
6. Settings > Face ID > Reset Face ID, enroll again, then get: `Missing`
   (`biometryCurrentSet` made the item unusable).
7. Delete: `Deleted`; a second delete: `Missing`. A set, then the plain
   `SystemStore::delete` (C: `rfRemoveCredential`) of the same service and
   account: a get gives `Missing`.
8. A set replaces a plain secret of the same service and account
   (`SystemStore::set`): the plain get then shows the Face ID prompt.
9. Without `RF_IOS_FACE_ID`: a get fails, the app does not end.
