# Linux

This page is about the Linux platform layer (`crates/rf-platform`,
`src/backend/wayland` and `src/backend/x11`). Most of it is about how the
Wayland backend reads its connection to the compositor, because a client
that reads too little can make the compositor wait.

## Which backend runs

`Platform::new` uses Wayland when `WAYLAND_DISPLAY` (or `WAYLAND_SOCKET`)
is set, else X11 when `DISPLAY` is set. When Wayland fails and `DISPLAY` is
set, it tries X11 (XWayland). `RF_PLATFORM=wayland`, `x11` or `headless`
forces one. Both backends load
their libraries at run time (`libwayland-client`, `libxkbcommon`, `libX11`),
so a program starts on a machine without them and gets an error from
`Platform::new`.

## The app lifecycle

What Linux tells about the app's life (`rf_platform::Lifecycle`, see [the guide](../guide/app-lifecycle.md)). Nothing here uses the session bus, and nothing polls: each source is one file descriptor in the loop's `poll`.

| change | Wayland | X11 |
|---|---|---|
| `Hidden`, `Shown` | the `suspended` state of xdg-shell 6 (the compositor says nobody can see the window: minimized, another workspace, covered), and `set_visible(false)` | `UnmapNotify` and `MapNotify` (a minimized window is unmapped), and `VisibilityNotify` fully obscured (a compositing manager never says that) |
| `Resume` | a `timerfd` on the wall clock with `TFD_TIMER_CANCEL_ON_SET`: the kernel ends it when the clock jumps at a wake, and `CLOCK_BOOTTIME` minus `CLOCK_MONOTONIC` tells a sleep of 2 s or more from a clock that was only set | the same |
| `Freeze` | not sent: only logind says the system goes to sleep (`PrepareForSleep` on the system bus) | the same |
| `LowMemory` | a PSI trigger on `/proc/pressure/memory` (150 ms of stall within 2 s); kernels before 6.4 allow it only to root, then nothing comes | the same |
| `Online`, `Offline` | a netlink socket hears of changes of links, addresses and routes; online means a default route in `/proc/net/route` or `/proc/net/ipv6_route` | the same |
| `QuitRequested` | not sent: a log out ends the app without asking it | the same |
| maximize | `xdg_toplevel.set_maximized`; the `maximized` state of the configure | `_NET_WM_STATE_MAXIMIZED_VERT` and `_HORZ` |
| screens (`Platform::monitors`) | empty: a Wayland client cannot place its windows | RandR 1.5 monitors (`XRRGetMonitors`), else the whole screen |

The test `the_suspended_state_hides_the_window` sends the configure states through the fake compositor of the Wayland tests.

## How the Wayland backend reads the socket

The compositor sends events (input, frame callbacks, configures, pings)
over a Unix socket. The app sends requests over the same socket. Each
direction has a buffer in the kernel and one in libwayland. When the app
does not read, the compositor's queue to the app fills up. Then:

- input waits in the socket, and the app does not see the keys;
- frame callbacks wait, and the frame clock stops;
- the compositor's pings get no answer. Hyprland and other compositors
  then say that the app does not respond, and may show a dialog;
- some compositors close the connection when their queue is full.

The backend follows these rules, so that this does not happen:

1. **Every `wait_events` reads the socket at least once.** It reads even
   when events are already waiting (events that the app added with
   `inject`, a key repeat, a frame timer). Without this, a loop that always
   has an event never reads. That was a bug: an app that injected an event
   in every turn read nothing for as long as it ran (no frame callbacks
   and no pings were handled). The test
   `events_made_by_the_app_do_not_stop_the_reading` checks the rule.
2. **A full socket never blocks the app alone.** When the compositor has
   not read our requests yet, `wl_display_flush` cannot send them all
   (`EAGAIN`). The backend then waits for the socket to take more
   (`POLLOUT`) *and* for events (`POLLIN`), and reads the events when they
   come. A compositor that waits for us to read before it reads our
   requests therefore cannot lock up with us. libwayland keeps the
   requests that did not fit and sends them with the next flush. The
   test `a_full_socket_both_ways_does_not_lock_up` makes both directions
   full at once.
3. **Pointer motion is merged.** A mouse can report 1000 or 8000 times a
   second. A `PointerMoved` right after a `PointerMoved` of the same window
   replaces it (only the newest position counts), and `PointerDelta`
   events (pointer lock) add up (no motion is lost). Motion is never
   merged across another event, so the order of moves, clicks and keys
   stays the same, and a key behind thousands of moves comes in the same
   turn. The X11 and Windows backends do the same
   (`backend::push_event`). The headless backend does not merge: a test
   gets exactly the events it injected. The test
   `a_flood_of_motion_is_merged_and_the_key_behind_it_comes` sends 20,000
   moves and a key.

The three tests run against a fake compositor on a socket pair
(`src/backend/wayland/fake_compositor.rs`). They need libwayland-client and
libxkbcommon, but no display server.

The app has a part too: call `wait_events` (or `rf_app::run`) every turn,
also while a game is paused or the window is hidden. A loop that stops
calling it stops the reading.

## When a window stops taking input

Run the app with `RF_PLATFORM_LOG=1`. Once a second the Wayland backend
prints a line like this:

```text
[rf-platform] wayland: 412 socket reads/s (the longest time without one 16.9 ms), 980 events/s to the app in 415 turns/s (at most 6 in one turn), 0 waits for a full socket
```

| what the line shows | what it means |
|---|---|
| reads every few milliseconds, the longest gap below a frame or two | the socket is read in time; look at the app's own handling of the keys |
| the longest gap is long (hundreds of ms or more) | the loop did not come back to `wait_events`: something in the turn blocks (a long frame, a wait for the GPU, a blocking call of the app) |
| no line at all for a while | the loop is stuck inside a call and never reaches `wait_events` |
| many waits for a full socket | the app sends more requests than the compositor reads; the backend reads meanwhile, so this costs time but does not lock up |
| "at most" is large (thousands) | events come faster than the app handles them; merged motion should keep this small |

With `RF_PLATFORM_LOG=1` the GPU renderer also prints how long its
presents take (`[rf-app] window 1: 61 GPU presents/s, ...`). A present that
waits blocks the loop, and no input is read meanwhile.

## Touch screens

Both backends send the fingers of a touch screen as
`Event::Pointer` with `PointerKind::Touch`, each finger with its own id
from down to up (see [Touch and pens](../guide/markup.md#touch-and-pens)).

| | Wayland | X11 |
|---|---|---|
| source | `wl_touch` of the seat, when the seat has touch (capability 4) | XInput 2.2 touch events (`XI_TouchBegin`, `XI_TouchUpdate`, `XI_TouchEnd`), asked for on every window; libXi is loaded with the first window |
| id | the protocol's id plus 1 (never 0, the mouse's id) | the touch id of the event |
| position | surface coordinates: our logical pixels at any scale | window pixels divided by the scale |
| up | has no position: the finger ends where it last moved | at its position |
| cancel | `wl_touch.cancel` (the compositor took the touches for a gesture of its own) ends every finger with `PointerPhase::Cancelled` | there is none |
| a touchpad | not a touch device: it stays the pointer | its touches (a dependent touch device) are left out; it moves the pointer as before |
| without it | a seat without touch: nothing | a server or libXi without XInput 2.2: the server's pointer events of the first finger, a mouse |

The moves of one finger merge while the app does not read them, as the
mouse's do. A touch closes popups that do not hold it, as a click does.
Pens are not there yet: on Wayland they come only through the tablet
protocol (`zwp_tablet_v2`), which the backend does not speak; on X11 a
pen is a mouse.

The tests: `two_fingers_come_with_their_ids_and_positions` and
`a_cancel_ends_every_finger` send `wl_touch` events through the fake
compositor; `touch_events_become_fingers_with_their_ids` (X11) and the
tests of `src/backend/touch.rs` check the translation. A real touch
screen is still to be tried on both (see below).

To try it on a touch screen: run the showcase, then drag a list with one
finger (it scrolls and flings), tap a button (one click), hold a finger
still (the context menu), drag a list with two fingers, swipe a card of
`input/swipe` sideways, and swipe in from the screen edge during a drag (the compositor may take
the touch: the press ends without a click).

## Key repeat

The compositor tells the repeat rate and delay. The backend repeats a
held key itself, with `Event::Key { repeat: true, .. }`. A key that opens
or closes something (Escape for a pause menu, Tab for an inventory)
should ignore repeats: else a held key opens and closes it many times a
second, and the app looks as if it did not take the key. The game HUD
example does this (`examples/game_hud/src/game.rs`, `Game::key`).

## Logins and secrets

rf-services' `credentials::SystemStore` (the feature `credentials`; C:
`rfSetCredential` and the other credential functions) keeps secrets in
the Secret Service: GNOME Keyring, KWallet or KeePassXC, whichever owns
`org.freedesktop.secrets` on the session bus. It talks to it through
libsecret 0.19 or newer, opened at run time (`libsecret-1.so.0`), so a
system without libsecret still runs the app; the calls then fail, and no
secret goes to a plain file. A read may make the keyring show its unlock
prompt; a list never does. The test in
`crates/rf-services/src/backend/linux/secret.rs` writes only to the
`session` collection, under a service name of its own that it removes, and
skips when no Secret Service runs (it never starts one). Linux has no
system password picker: `Services::pick_password` fails at once. Password
managers fill renderfi's fields through AT-SPI (the role `password text`
for password fields). Linux has no secrets behind biometry:
`Services::biometric` (C: `rfBiometric`) answers a biometry of `None`,
and a set or a get fails. See [credentials.md](../guide/credentials.md).

## The network: libcurl

rf-http and rf-net do HTTP through libcurl (`libcurl.so.4`, opened at run
time). One multi handle for the process, driven by the thread
`rf-http-curl`, keeps the connections: at most 6 to one host, and many
HTTP/2 requests as streams of one connection (libcurl needs nghttp2 for
that, as the builds of the distributions have). Streamed requests run on
a thread and a connection of their own. libcurl older than 7.68 has no
`curl_multi_poll`: there every request uses its own connection, as before.
The address check of sandboxed documents needs libcurl 7.80.

This is the one system where the network runs in the tests
(`crates/rf-net/tests/reuse.rs`, `cache.rs`, `local.rs`). The list for a
check by hand is [What to test on each system](../guide/networking.md#what-to-test-on-each-system).
