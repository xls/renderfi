# The app lifecycle

A browser tells a page when nobody can see it, when it is frozen and when it goes away. renderfi tells a native app the same things, and does the right thing for it by itself: a window that nobody can see draws nothing.

This page has the lifecycle events, the `env.*` signals for markup, what a hidden window does, saving before the app quits, and how window places and dock layouts come back on the next start.

## The events

`rf_platform::Event::Lifecycle { window, change }` comes from `Platform::wait_events` like every other event. `change` is a `rf_platform::Lifecycle`:

| `Lifecycle` | the web | what it means |
|---|---|---|
| `Shown` | `visibilitychange` to `visible` | the window can be seen again |
| `Hidden` | `visibilitychange` to `hidden` | the window is minimized, fully covered (where the system tells), on another virtual desktop, or the tab is in the background |
| `Freeze` | `freeze`, `pagehide` into the back-forward cache | the system goes to sleep: save what must not get lost |
| `Resume` | `resume`, `pageshow` from the cache | the system woke up: times jumped, check timers and connections |
| `LowMemory` | none | the system is low on memory: drop caches |
| `QuitRequested` | `beforeunload`, `pagehide` | log out, shut down, Cmd+Q, the tab closes: save now |
| `Online`, `Offline` | `online`, `offline` | the network can be reached, or not |

`Shown` and `Hidden` name a window. The others are for the whole app and come with `WindowId::APP`, which no window has: code that hands events to the window they name passes them by. `rf_app::AppWindow::event` takes both kinds, so give the app-wide ones to every window.

Focus and blur of a window are the `Focused` event, as before.

What each system tells is in the platform notes ([Linux](../platforms/linux.md), [Windows](../platforms/windows.md), [macOS](../platforms/macos.md), [the web](../platforms/web.md)). In short: every system tells when a window is minimized and when the app is asked to quit; sleep and wake, covered windows, low memory and the network are told where the system has a cheap way to say so. Nothing here polls: an idle app gets no wake-ups for it.

## env.visible, env.focused, env.online

Markup reads the state as signals, like the web's `document.visibilityState`, `document.hasFocus()` and `navigator.onLine`:

```rust
// from: crates/renderfi/examples/guide_lifecycle.rs#env-markup
/// Markup that follows the window's life: `env.visible` (the web's
/// `document.visibilityState`), `env.focused` (`document.hasFocus()`)
/// and `env.online` (`navigator.onLine`).
const STATUS: &str = r#"<box class="app" style="flex-direction: column; gap: 6">
  <text class={env.online ? "" : "warning"}>{env.online ? "Online" : "Offline: changes wait"}</text>
  <text>{env.focused ? "Typing goes here" : "Click to type"}</text>
  <box class="spinner" style={env.visible ? "" : "animation-play-state: paused"}/>
</box>"#;
```

`AppWindow` keeps them up to date. An embedder without `AppWindow` calls `Ui::set_page_state(PageState { visible, focused, online })`.

## A hidden window rests

Like a page in a background tab, an `AppWindow` that nobody can see (`Hidden`, or the app is frozen):

- draws no frames and asks the display for none, so animations, transitions and the GPU stop;
- lets the app's own timers (`WindowUi::timeout`, `rfSetTimer`) wake the loop at most once a second;
- still updates its UI when something wakes the loop (a network answer, a signal from a thread): signals, watches and actions go on, nothing is drawn.

When it is shown again it draws one frame at once, at the time it is now, and animations go on from there. `AppWindow::is_shown` says which state it is in, and `AppWindow::life_stats` counts the turns of the loop while hidden and the times it was shown again (the tests use it to check that a hidden window has no wake-ups).

## Before the app quits

On `QuitRequested` save at once: the system may end the app soon after. When the app has work that is not saved, `Platform::set_prevent_quit(true)` refuses the system's quit where it can:

- Windows: log off and shut down wait and show "Unsaved work".
- macOS: Cmd+Q, the Dock's Quit and log out are cancelled (the windows get `CloseRequested` too, as before).
- The web: the browser asks the user before the page goes (`beforeunload`).
- Linux: the desktop does not ask an app without the session bus, so nothing comes.

The app then asks the user or saves, and quits by itself.

## Window places and dock layouts

`rf_app::SavedState` keeps keys and values from one run to the next: a small text file `saved-state.txt` in the app's settings folder (`$XDG_CONFIG_HOME/<app>` or `~/.config/<app>` on Linux, `%APPDATA%\<app>` on Windows, `~/Library/Application Support/<app>` on macOS) and `localStorage` on the web.

- `restore_window` puts the saved size and place of a window into its `WindowDesc` before it opens, checked against the screens there are now (`Platform::monitors`): a place no screen shows any more (the screen was unplugged) moves to the middle of a screen that is there, and a window larger than its screen gets the screen's size. `apply_window` maximizes it or makes it fullscreen after it opened.
- `observe` notes a new size, maximized and fullscreen from the window's events, and keeps the normal size while the window is maximized.
- `set_dock` and `dock` keep the text of `Dock::save` (which panel is where, the sizes, the active tabs and the floating groups) for `Dock::restore`.
- With `set_autosave` the file is written a moment after the last change (a drag of a window edge writes once), and at once on a close request, a quit request or a freeze. `timeout` tells the loop when; it is `None` while nothing waits.

```rust
// from: crates/renderfi/examples/guide_lifecycle.rs#lifecycle
/// A window whose place, size and dock layout come back on the next
/// start, that stops drawing while nobody can see it, and saves before
/// the app quits. `saved` is `SavedState::open("my-app")` in an app.
pub fn run(platform: &mut pf::Platform, mut saved: SavedState) -> Result<SavedState, pf::Error> {
    // write a moment after the last change, and at once on close or quit
    saved.set_autosave(Some(rf_app::saved::AUTOSAVE_DELAY));
    let mut ui = base_ui();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    let mut dock = Dock::attach(&mut ui, root).unwrap();
    if let Some(layout) = saved.dock("main") {
        let _ = dock.restore(&mut ui, layout); // a damaged layout changes nothing
    }
    // the size and place of the last run, checked against the screens there are now
    let mut desc = pf::WindowDesc { title: "Notes".into(), width: 800, height: 600, ..Default::default() };
    let placement = saved.restore_window("main", &mut desc, &platform.monitors());
    let mut win = AppWindow::open(platform, &desc, ui, None)?;
    if let Some(p) = &placement {
        SavedState::apply_window(p, &mut win.window); // maximized, fullscreen
    }
    let mut unsaved = false;
    loop {
        let timeout = [win.timeout(), saved.timeout()].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            saved.observe("main", &win.window, platform, &event);
            match event {
                pf::Event::CloseRequested { .. } => return Ok(saved),
                pf::Event::Lifecycle { change: pf::Lifecycle::QuitRequested, .. } => {
                    // log out, shut down, Cmd+Q, the tab closes: save now
                    saved.set_dock("main", &dock.save(&win.ui));
                    let _ = saved.save();
                    return Ok(saved);
                }
                pf::Event::Lifecycle { change: pf::Lifecycle::LowMemory, .. } => {
                    // drop what can be made again
                }
                _ => {}
            }
            // hidden, frozen, online: the window and `env.*` follow by themselves
            for action in win.event(&event) {
                if dock.handle(&mut win.ui, &action) {
                    saved.set_dock("main", &dock.save(&win.ui));
                    continue;
                }
                unsaved = true; // an edit of the app
            }
        }
        // with unsaved work the system's quit is refused where it can be
        // (the web: the browser asks the user first, like `beforeunload`)
        platform.set_prevent_quit(unsaved);
        dock.frame(&mut win.ui);
        saved.tick(); // writes when the wait after the last change is over
        win.draw(); // a hidden window draws nothing and asks for no frames
    }
}
```

The dock's floating groups are part of its layout: a tab dropped with Shift held floats its panel at the pointer, `Dock::float_panel` floats one from code, and the empty part of a floating tab strip moves the group.

## From C and the bindings

- `RF_APP_EVENT_LIFECYCLE` with `RfAppEvent.lifecycle` (an `RfLifecycle`); `window` is NULL for the whole app. Hidden windows stop drawing in `rfRun` and `rfRenderWindow` by themselves.
- `RfWindowState.shown` and `RfWindowState.maximized`; `rfSetWindowMaximized`.
- `rfSetPreventQuit`.
- `rfOpenSavedState` with an `RfSavedStateInfo` (folder, path, autosave time). A window with `RfWindowCreateInfo.stateKey` opens where it was and is followed from then on. `rfGetSavedValue` and `rfSetSavedValue` keep the app's own values, like a dock layout from `rfDockSaveLayout`; `rfSaveState` writes now.
