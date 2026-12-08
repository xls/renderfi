# Inspecting a running app

renderfi apps can be looked into while they run, like a web page in a browser's developer tools:

- the **inspector**, a panel inside the app: pick an element with the mouse, see its styles, change them live;
- the **inspection protocol**, JSON over a local socket: every tool uses it;
- **`rf-inspect`**, a command-line client of the protocol: for scripts, tests and AI agents.

An app on a **phone** is inspected and profiled from the desktop with the same tools: see [Remote devices](#remote-devices).

The **layout editor** is built on these: it moves, resizes and inserts elements in the running app and writes the changes into your `.rfml` and `.css` files. It has its own page: [Editing layouts at run time](editing-layouts.md).

## Turn it on in your app

The developer tools are **add-ins** of the app's UI. One line puts them in:

```text
rf_app::tools::install(&mut ui);                 // once, after the UI is made
rf_app::tools::set_app_name(&mut ui, "notes");   // optional: the name rf-inspect shows
```

That is all. The app's loop needs no other line. The building blocks every app uses already call the tools:

- `FrameClock::event` takes the tools' events before the app looks at them: their shortcuts, the events of their own windows, and the keys while a tool's text field has the keyboard, or the pointer while it is over a tool;
- `Ui::input` gives every other input to the tools first, so input over a tool never reaches the app;
- `FrameClock::begin` gives the tools their turn: they answer protocol clients and open, close and draw their own windows;
- `FrameClock::timeout` wakes the loop when a tool needs it;
- `Renderer::draw` draws the tools over the app.

`AppWindow`, `rf_app::run` and the C API (`rfInstallTools`) use these, so the line works in every kind of loop.

| keys | tool |
|---|---|
| Ctrl+Shift+P | the profiler: show and hide |
| Ctrl+Shift+I | the inspector: show and hide |
| Ctrl+Shift+C | the inspector: pick an element |
| Ctrl+Shift+E | the layout editor: on and off |

To pick the tools, use `install_with`:

```text
use rf_app::tools::{Protocol, Tools};
rf_app::tools::install_with(&mut ui, Tools { profiler: true, inspector: true, editor: false, protocol: Protocol::LocalOnly });
```

To reach a tool from code (open it, move it into a dock panel, read its state), use `rf_app::tools::with_profiler(&mut ui, |p, ui| ...)` and `rf_app::tools::with_inspector(&mut ui, |i, ui| ...)`. `rf_app::tools::set_editing(&mut ui, true)` starts the layout editor.

### No line at all

Start the app with `RF_TOOLS=1`, `RF_MODE=debug` or `RF_MODE=editor`. Then rf-app installs the tools by itself at the first frame of each app window. `RF_TOOLS=0` keeps them out. This needs a build with rf-app's `tools` feature (it is on by default).

### Security

The profiler, the inspector and the editor are UIs inside the app's window: only the person at the screen uses them. The protocol is different: its socket lets a client read the app and click and type in it. So:

- The socket is **local only**: a Unix socket in a folder only the user can read. On Windows, and with `RF_INSPECT=tcp`, it is TCP on 127.0.0.1. A client also needs the token of the endpoint file. (The one exception is the remote listener for phones, which has rules of its own: [Remote devices](#remote-devices).)
- It opens in debug and editor mode, or when `RF_INSPECT` is set. It stays shut on the headless backend, where tests run, unless `RF_INSPECT` is set. `RF_INSPECT=0` keeps it shut.
- A **release build** never opens it because of the environment alone. The app must say so in code: `protocol: Protocol::LocalOnlyInRelease`. Do this only behind a choice of the user, such as a command line flag. (The modeler and vterm do it when started with `--inspect`.) `Protocol::Off` never opens it.

See [security.md](../security.md).

| You want | Do this |
|---|---|
| the tools with no code | `RF_TOOLS=1 ./app` (or `RF_MODE=debug`) |
| the protocol in a release build | `RF_INSPECT=1 ./app`, and `Protocol::LocalOnlyInRelease` in the app |
| never, also in a debug build | `RF_INSPECT=0` (the protocol and the panel), `RF_INSPECT=no-panel` (the protocol without the panel), `RF_TOOLS=0` (no tools by themselves) |
| the panel open at the start | `RF_INSPECT=open` (over the window), `RF_INSPECT=window` (its own window) |
| TCP instead of a Unix socket | `RF_INSPECT=tcp` (the value is a list: `RF_INSPECT=window,tcp`) |
| the tools of the desktop for an app on a phone | `RF_INSPECT=remote` (USB) or `RF_INSPECT=lan` (Wi-Fi), in a debug build or a build with the feature `remote-inspect`: [Remote devices](#remote-devices) |

### Add-ins of your own

A tool of your own is an add-in too. Implement `rf_app::AddIn` (every method has a default) and put it in with `rf_app::add_in(&mut ui, my_tool)`. Its hooks are called in the order the add-ins were added:

| hook | when |
|---|---|
| `event` | an input of the app's UI, before the app sees it; true keeps it |
| `claims` | what the clock takes for it before the app looks at an event: shortcuts, the keyboard, the pointer, parts of the window |
| `frame` | once per turn of the loop, after the events (`FrameContext` has the app's window, its renderer and the window system, for windows of its own) |
| `windows`, `window_event` | the windows of its own, and their events (the app never sees them) |
| `timeout` | when it wants its next turn |
| `overlay` | its own UI, drawn over the app's picture |
| `paste` | pasted text it asked for |

A tool with the three places of the profiler and the inspector (over the app, a panel, its own window) implements `rf_tool::Tool`; `rf_app::add_in(&mut ui, rf_app::tools::ToolAddIn::new(tool))` makes the windows for it. `rf_app::with_add_in::<MyTool, _>(&mut ui, |t, ui| ...)` reaches it later, and `rf_app::remove_add_in::<MyTool>(&mut ui)` takes it out.

What it costs: a UI without add-ins pays one branch per input event and one per frame. With the tools in and closed, a turn of the loop costs well under a microsecond. When the protocol is on and nobody talks, a turn costs one atomic load (about 2 ns). An open inspector with nothing new to show costs under a microsecond per turn; a refresh of its panel is about 0.4 ms for the modeler, at most ten times a second. Source positions (`theme.css:42`) are not kept in release mode. Without rf-app's `tools` feature, `install` does nothing and the tools are not in the program.

## The inspector

| Key | What it does |
|---|---|
| **Ctrl+Shift+C** | Pick: move the mouse over the app, click an element. The click does not reach the app, and the pick ends. Escape ends it too. |
| **Ctrl+Shift+I** | Show or hide the inspector where it is. |
| **Ctrl+Shift+E** | Start or end the layout editor ([editing-layouts.md](editing-layouts.md)). |

While you pick, the element under the pointer is marked like in a browser: the content area blue, the padding green, the border yellow, the margin orange, and a label with the type, the classes and the size. For a flex or grid container the items are outlined and the free room between them is tinted.

The panel has the element tree at the top and tabs below it:

- **Elements** (the tree): click a row to select a node, click its arrow to open it. The row under the pointer marks its node in the app.
- **Styles**: `element.style` (what is set on the node itself), then the rules that match, the strongest first, each with its file and line. A value that another rule overrides is crossed out. Then what the node inherits.
  - Click a checkbox to switch a declaration off, and again to switch it on.
  - Click a value and type: the app changes with every key. A value the property cannot take gets a red frame, and nothing changes.
  - The last row of each rule adds a property: type `color: red` and press Enter.
- **Computed**: the value of every style property.
- **Layout**: the box model with its numbers, the flex and grid values, and "Keep the overlay on" (the mark stays on the selected node).
- **Access**: role, name, value, states and actions, as a screen reader gets them.
- **Props**: first the node's **bindings** and **handlers** ([below](#data-bindings)), then the properties of the node's type (not the styles), also those of a native widget. Type a value and press Enter to set it. A text property that comes from a language key (`text` with `text-key`, `label` with `label-key`, `title`, `tooltip`, `placeholder`) shows the text of the language on show, and the line under it says `editing translation 'menu.file' (en)`. A change sets the key's text in that language, and every node with the key shows it. **Edit only this node** takes the key away from this node and gives it the text as its own. Placeholders such as `{count}` are marked, and a text that drops one that the markup passes gets a warning.
- **Signals**: the state of the app by name, as a tree: edit values live, see who reads a signal, and the change log of every write ([below](#data-bindings)).
- **Lang**: the key of the selected node in every loaded language side by side, each one editable (a language without the key is marked); a list of all keys with a search, a switch for the keys of the selected subtree, and a mark on keys that some language does not have; and a button to switch the app's language.
- **Changes**: every live edit with a Revert button, the edits as a CSS diff, and Revert all.
- **Animations**: the transitions and keyframe animations that run, and buttons for their clock ([below](#the-animations-tab)).
- **Console**: the app's log lines, and a line to type protocol calls and selectors into ([below](#the-console-tab)).

Edits are **live edits**: the stylesheets keep what was loaded, and the edits lie over them (`ui.style_edits()`), also after a hot reload of the file. Nothing is written to your files (the [layout editor](editing-layouts.md) writes them: its Save puts the rule edits into the stylesheet files). The diff shows what to change in them:

```text
/* themes/dark.css:14 */
.panel {
-  padding: 8;
+  padding: 12;
+  gap: 6;
}
```

The inspector has three places, like the profiler. **Detach** puts it into its own window, **Attach** brings it back; **Dock** asks the app for a panel (the modeler docks it beside the properties). Its own work is recorded on the profiler lane "inspector", so the profiler's numbers for your app stay your app's.

In each place the app keeps its input, as with a browser's developer tools. The inspector takes only the input for its own panel: a click, a drag or the wheel over the panel, and the keys while the panel has the keyboard (it was clicked last, or one of its fields is edited). A click in the app gives the keys back. Only a pick takes a click in the app (one click; Escape ends a pick that waits). The [layout editor](editing-layouts.md) is the one mode that takes the app's pointer and keys, as a design tool does; its Edit button shows that it is on. A pick, the layout editor and what the panel shows stay as they are when you dock, detach or attach it.

### The Animations tab

Every transition and keyframe animation that runs now, grouped by node. Finished ones show too while they keep their end value (`fill: forwards`). For each:

- what it is: `transition opacity  1 -> 0`, or `animation spin` with the first and the last keyframe;
- the easing curve, drawn, and the timing: `2s ease-in-out, delay 500ms, infinite x alternate, iteration 3`;
- a progress bar for the iteration it is in, and its state: running, paused (`animation-play-state`) or finished;
- the rule it comes from, `.spinner { }  theme.css:12`, and the line of the `@keyframes`. A click on it selects the node and shows the rule in **Styles**.

A click on a node's name selects it; **Replay** starts its animations again.

The buttons work on the **animation clock**: the time all transitions and animations of the app see.

| Button | What it does |
|---|---|
| **Pause** / **Resume** | Stop the clock: everything stands where it is. Again: it runs on. |
| **0.1x**, **0.25x**, **1x** | Run the clock ten times slower, four times slower, or at real time. |
| the scrubber | A click or a drag moves the clock to that time and stops it. Each line on it is one animation, from its start to its end (an infinite one counts three iterations). |
| **Replay all** | Start every animation again from its beginning. |

The clock is the app's (`Ui::set_animation_clock`, `Ui::seek_animations`, `Ui::replay_animations`): an app without a tool has none, and its animations run on the UI clock. While the clock is paused, the app's loop sleeps: a paused animation asks for no frames.

### Data bindings

The inspector shows the data bindings of the app, like the developer tools of Vue and Solid. It reads them through the protocol's `Signals` domain, so the stand-alone inspector shows the same.

**Bindings of the selected node** (at the top of **Props**). Each bound attribute and text has a row:

```text
class  {["row", done && "done"]}                          line 12
       = "row done"
       reads  done
text   "Total: {cart.total}"                               line 13
       = "Total: 20"
       reads  cart.total
value  {bind form.name}  two-way                           line 14
       = "Ada"
```

- the attribute, the expression as it is in the markup, and its line (in debug and editor mode, which keep source positions);
- the value now;
- the signals it reads. A click on one shows it in the **Signals** tab;
- `two-way` marks a `{bind path}`;
- an error shows at its binding in red: a value whose type an operator cannot take, or a value the property cannot take. An expression that does not parse stops the load of the markup; the Console shows that error with its line.

Below them, the **handlers** (`on-click={count = count + 1}`) with the signal each one writes and its line.

**The Signals tab** has three parts:

- **Values**: every signal as a tree of its path (`cart` holds `cart.price`, `cart.qty` and `cart.total`). A click on an arrow closes or opens a group; the field at the top searches the paths (it also finds the fields of the rows of lists). A name in grey has no readers.
  - Edit a value in its field and press Enter. The value keeps its type: a number stays a number (text that is not a number is not written, the field turns red), text stays text, a boolean is a switch. A computed signal cannot be written.
  - The write goes through the normal write path of signals (`Signals.setValue`), as one step: everything that reads the signal follows in the same frame. **Undo** takes the last edit back; it counts the steps.
- **The selected signal** (click its name): the nodes that read it are marked in the app with a green outline, and listed under it (a click selects the node). A computed signal shows its expression, the signals it reads (each a link), how often it was computed and when the last time was, and whether it is stale. A list shows its rows as JSON, and a group its values as a JSON object: edit them and press Enter to write them as one step.
- **Changes**: the change log, newest first. Each write has its time (the UI clock), the path (a link to the signal), the old and the new value, and its source: `code` (Rust), `C API` (C, C++ and the language bindings), `another thread` (a `SignalSender`), `handler on-click {...}  line 4` (a click selects the node), `two-way text of input#name` (the user changed a bound field), `inspector` (an edit in this tab). **Pause** stops the recording and keeps what is there; **Clear** forgets it.

**What the change log costs.** It is off until a tool turns it on: the inspector while its panel is open, the stand-alone inspector while it is attached, a client with `Signals.enable`. Off, a write checks one boolean more and records nothing (`SignalStats::logged` stays 0); the test `the_change_log_costs_nothing_while_it_is_off` checks that. On, it keeps the newest 1000 writes in a ring (`Signals.enable` takes another `capacity`), so its memory has a bound. In Rust: `ui.set_signal_log(Some(0))`, `ui.signal_log(since)`, `ui.node_bindings(node)`.

### The Console tab

The app's log lines, newest at the bottom:

- what the app writes with `renderfi::log_info!("notes", "loaded {} notes", n)` (also `log_error!`, `log_warn!`, `log_debug!`);
- the warnings of the UI: CSS and markup problems, images that are missing, components that do not load. A warning that names a place shows it on the right: `theme.css:14:3`;
- changes that failed (`Ui::take_errors`), as errors.

The buttons filter by level (**Errors** shows only errors, **Warnings** errors and warnings, and so on), the field by text. **Clear** forgets the lines.

The line at the bottom runs what you type. There is no script language: a line is a protocol call or a selector.

| Type | What happens |
|---|---|
| `$('button.primary')` | The nodes the selector finds are listed; the first one is selected. A click on one selects it. |
| `$('timeline >> key[time=12]')` | The same for parts of native widgets. |
| `DOM.getBoxModel {"nodeId": $0}` | A protocol method with JSON parameters. `$0` is the node selected in the inspector. The answer is printed. |
| `Animation.pause` | A method with no parameters. |
| `help` | What can be typed. |
| `clear` | Empty the console. |

**What the log hook costs.** The hook is in the core (`rf_util::log`, re-exported as `renderfi::log`). While no tool listens, a log line costs one atomic load: its text is not even made. The protocol's socket listens once it is on, the inspector once it is opened. Then the newest 2000 lines are kept.

## rf-inspect

```sh
cargo build --release -p rf-inspect-cli      # target/release/rf-inspect
rf-inspect list                              # the apps that can be inspected
rf-inspect tree 2                            # the node tree, two levels deep
rf-inspect snapshot                          # every element: role, name, state, ref
rf-inspect find role=button name=Save        # elements by role and name
rf-inspect styles '#save'                    # matched rules with file:line
rf-inspect set-style '#save' color '#ff0000' # a live edit of the node's own style
rf-inspect set-rule rule:theme:12 padding 12 # a live edit of a rule (the id is in 'styles')
rf-inspect diff                              # the live edits as a CSS diff
rf-inspect revert                            # take them all back
rf-inspect click role=button name=Save       # click, as a user would
rf-inspect type 'Buy milk' role=textbox name=Note
rf-inspect press Enter
rf-inspect wait text='Buy milk' visible 3000 # wait up to 3 seconds
rf-inspect screenshot shot.png               # the UI as a PNG
rf-inspect lang list                         # the languages: code, file, keys, which one is on show
rf-inspect lang get menu.file                # a key in every language, and the nodes that use it
rf-inspect lang set menu.file Files --lang de    # a key's text (default: the language on show)
rf-inspect lang keys menu                    # every key with "menu", missing ones marked
rf-inspect lang use de                       # show another language (lang off: none)
rf-inspect memory                            # memory by category: bytes, peak, change, leak hints
rf-inspect memory snapshot                   # keep a snapshot (the app keeps the latest 16)
rf-inspect memory diff                       # what grew since the snapshot, nodes by type too
rf-inspect edit on                           # the layout editor: see editing-layouts.md
rf-inspect edit move '#two' into '#bar' before '#one'
rf-inspect edit diff                         # what 'edit save' would write
rf-inspect call DOM.getBoxModel '{"nodeId": 4294967338}'    # any method
rf-inspect anim                              # the transitions and animations, and the clock
rf-inspect anim rate 0.25                    # four times slower (pause, resume, seek 12.5, replay '#dot')
rf-inspect log --level warn                  # the app's warnings and errors (log follow: as they come)
rf-inspect eval "\$('button.primary')"       # a line as the console reads it
rf-inspect profile --frames 120              # frame times, and the zones that take the most time
rf-inspect profile --save app.rftrace        # ... and a capture file that the profiler loads
rf-inspect --connect 127.0.0.1:47815 tree    # an app on a phone (see Remote devices)
```

- A **target** is a CSS selector (`'#save'`), `key=value` pairs (`role=button name=Save`, `text='Open file'`, `id=save`, `nth=1`, `visible=true`), a node id (the number that `tree`, `find` and `snapshot` print), or for `click` and `hover` a point (`120,48`).
- With several apps running, pick one with `--pid 1234` or `--app modeler`.
- `--json` prints the protocol's answer as JSON.
- The exit code is 0 when the command worked. An error goes to stderr and says what to do.
- `click` aims at the middle of what shows of the element. It scrolls the element into view first, and it **fails** when a user could not click there: hidden, disabled, or covered by something else. The error names what covers it.

## The inspector in its own program

`rf-inspect-ui` is the inspector in a window of its own, for an app in another process. It talks to the app over the app's inspection socket, so the app needs nothing new: any app that serves the protocol can be inspected. It has the **profiler** too, under the app's picture (the Profiler button, or `--profiler`): the same viewer as in the app, fed with the app's trace records over the same connection. The app can also be on another device: `--connect HOST:PORT` ([Remote devices](#remote-devices)).

```sh
RF_MODE=debug cargo run -p modeler &           # an app that serves the protocol
cargo run -p rf-inspect-ui                      # the only app that runs
cargo run -p rf-inspect-ui -- --connect 48213   # by pid, TCP port or app name
cargo run -p rf-inspect-ui -- --list            # the apps that can be inspected
```

The window has the app's picture on the left and the inspector's panel on the right: the same panel, with every tab. The panel reaches the app only through the protocol, here over the socket.

- **The picture** comes on request (`Page.captureFrame`), at most 20 times a second and only when something changed. It is scaled to fit the window, and only the box of pixels that changed since the last frame is sent, as runs of pixels. When nothing changed, the app does not even draw. The picture is drawn by the CPU renderer: GPU render targets (3D views) are empty in it.
- **The pointer** over the picture goes to the app: hover, click, scroll. With **Pick** on, a click selects the element under the pointer, and the app does not get the click.
- **Keys** go to the panel's fields, not to the app.

What protects the app is what protects the socket (see [Who may connect](#the-protocol)): it is local only, it needs the token of the endpoint file, and a release build serves it only when the app says so in code (`Protocol::LocalOnlyInRelease`). The tool itself is a client: it opens no socket.

From Rust, `rf_inspector::RemoteInspector::connect(&endpoint)` gives the same as a UI to draw in your own window: pass it the window's input (`event`), call `frame(width, height)` once per turn, and draw `ui_mut()`. `rf_inspect_ui::Viewer` (the library of the tool) is the inspector with the profiler.

## Remote devices

An app on a phone or a tablet (iOS, Android) can be profiled and inspected from the desktop. The app serves the same protocol over TCP. The desktop shows the same inspector panel and the same profiler as in the app, at full size. There are two ways to make the connection:

- **The app dials the desktop tool** (`RF_INSPECT=connect`): the desktop tool listens and prints a key, the app connects to it and proves the key. This is the way for **Wi-Fi**, and on Android it works over USB too (`adb reverse`). Nothing to type: the scripts pass the address and the key.
- **The desktop tool connects to the app** (`RF_INSPECT=remote` or `lan`): the app listens and shows a pairing code. This is the way for **USB** on iOS (`iproxy`) and Android (`adb forward`).

```text
 phone: the app                              desktop
+----------------------------+             +---------------------------------+
| rf-trace rings             |  Wi-Fi: the | rf-inspect-ui --listen          |
| rf-inspect server          |  app dials  |   (prints the address, a key)   |
|   dials RF_INSPECT_HOST    | ----------> |   the inspector panel           |
|   or: remote listener      | <---------- |   the profiler (Profiler.data)  |
|   and pairing code (USB)   |  USB: the   | rf-inspect-ui --connect ...     |
+----------------------------+  tool dials +---------------------------------+
```

### Wi-Fi: the app dials the desktop tool

On the computer, one command starts the desktop tool and the app:

```sh
# Android: build and install once with the feature, then:
scripts/remote_android.sh --wifi --start com.renderfi.showcase
# iOS (on a Mac): build with RF_INSPECT=connect, so the Info.plist asks for the local network
RF_INSPECT=connect scripts/build_ios.sh showcase --device --features rf-app/remote-inspect
scripts/remote_ios.sh --wifi --start com.renderfi.showcase
```

The script starts `rf-inspect-ui --listen`, reads the address and the key that it prints, and starts the app with three variables. The inspector and profiler window opens when the app has dialed in. Ctrl+C ends it. Step by step, this is:

```sh
rf-inspect-ui --listen            # listens on port 47816 and prints:
# rf-inspect-ui: listening for apps on port 47816; start the app with:
# RF_INSPECT=connect RF_INSPECT_HOST=192.168.1.20:47816 RF_INSPECT_KEY=3f9a0c...
RF_INSPECT=connect RF_INSPECT_HOST=192.168.1.20:47816 RF_INSPECT_KEY=3f9a0c... \
  scripts/build_android.sh showcase --device --run --features rf-app/remote-inspect
```

- `rf-inspect-ui --listen [PORT]` listens on every IPv4 address of the computer (default port 47816). It makes a new **key** at each start (16 random bytes as hex; `--key KEY` gives one), prints the computer's address in the local network and the line for the app, and waits. `rf-inspect --listen [PORT] <command>` does the same and runs one command on the first app.
- `RF_INSPECT=connect`: the app dials `RF_INSPECT_HOST` (`host:port`; without a port 47816) and proves `RF_INSPECT_KEY`. It opens **no listening port** on the phone.
- **The key is never sent.** The same exchange as the pairing code (`Inspector.pair`, `Inspector.attach` with a proof, see [Pairing](#pairing)) goes from the desktop tool to the app, with the key in place of the code. The app checks the desktop tool's proof, then the desktop tool checks the app's. A wrong key gets one error, and the connection ends. There is no session token and no lock: the key is too long to guess.
- **Several apps** may dial one desktop tool. The terminal lists them; Ctrl+Tab in the window shows the next one. An app that dials again takes the place of its old viewer.
- **It dials again.** When the desktop tool restarts or the network drops, the app dials again: first after half a second, then with a wait that doubles, up to 30 seconds. A desktop tool started again with the same `--key` gets the app back by itself.
- Until a desktop tool is attached, the app's banner says what it dials and why the last try failed. The log has the same lines (`inspect: dialing 192.168.1.20:47816 for remote inspection: ...`). `rf_app::tools::dialing(&mut ui)` gives it to an app that wants to show it itself.
- The same build rule as for the listener holds: a debug build, or a release build with rf-app's feature `remote-inspect`. A release build without the feature dials nothing.
- The app dials only addresses of the device itself and of the local network (private, link-local, loopback). The desktop tool takes only peers of the local network.
- **iOS** asks the person once whether the app may use the local network. The app's `Info.plist` needs `NSLocalNetworkUsageDescription`: `scripts/build_ios.sh` writes it when `RF_INSPECT` has `connect` (or `lan`) at build time. The first try may fail until the person allows it; the app dials again.
- **macOS** asks once whether `rf-inspect-ui` may take incoming connections (the application firewall). Allow it, else no phone reaches it. On Linux and Windows a firewall may block port 47816 too.
- **Android over USB**: `adb reverse tcp:47816 tcp:47816` makes port 47816 of the phone's `127.0.0.1` reach the computer. Then the app dials `RF_INSPECT_HOST=127.0.0.1:47816`, and nothing goes over the air: `scripts/remote_android.sh --reverse --start com.renderfi.showcase` does it all. On Android the variables reach the app through the system properties `debug.renderfi.env` and `debug.renderfi.env2` (91 bytes each, so the key goes into the second one). Other apps on the phone can read them while the app starts: with the key they could dial the desktop tool, never the app.
- **The traffic is not encrypted**, as with the pairing code. Use Wi-Fi only on a network you trust.

Errors in plain words, on both sides:

| What happens | The app's banner and log | The desktop tool |
|---|---|---|
| the keys differ | `the desktop tool at ... has another key: RF_INSPECT_KEY must be the key that rf-inspect-ui --listen printed` | `notes from 192.168.1.5 was refused: wrong key: ...` |
| nothing listens there | `nothing listens on ...: start rf-inspect-ui --listen on the computer ...` | (nothing) |
| no answer (a firewall, another network) | `... does not answer: is the computer on the same Wi-Fi, and does its firewall let rf-inspect-ui take connections on port 47816?` | (nothing) |
| no way to the address (iOS without the local network permission) | `there is no way to ... from this device ...`, on iOS with where to allow it | (nothing) |
| an address on the internet | `RF_INSPECT_HOST=... is not an address of this device or of the local network` | (nothing) |
| the key is missing or too short | `inspect: no remote inspection (RF_INSPECT_KEY is too short: ...)` | (nothing) |

### When the remote listener is there

| Build | The remote listener |
|---|---|
| a debug build | in the program; it opens only when `RF_INSPECT` has `remote` or `lan` (or dials with `connect`) |
| a release build with rf-app's feature `remote-inspect` | the same |
| a release build without the feature | **not in the program**. No environment variable and no code can open it |

- `RF_INSPECT=remote`: listen on the device's own loopback address (`127.0.0.1`). Only a forwarded USB port reaches it.
- `RF_INSPECT=lan`: listen on the address of the Wi-Fi (the interface of the default route). `RF_INSPECT_BIND=192.168.1.20` names another address of the device.
- `RF_INSPECT_PORT=47815` is the port (default 47815).
- `RF_INSPECT=0`, `Protocol::Off` and a UI without the tools keep it shut.

A debug app without `remote` or `lan` in `RF_INSPECT` has no remote listener. The listener binds one address, never all of them.

The feature is the app's yes for release builds: with it `RF_INSPECT=remote` is enough, and no `Protocol::LocalOnlyInRelease` is needed (that one is about the local socket). So turn the feature on only in builds for a test phone:

```sh
cargo build --release -p notes --features rf-app/remote-inspect
```

**How to make sure a shipped app has none.** Do not turn on the feature, and look:

```sh
cargo tree -p notes -e features,no-dev -i rf-inspect | grep remote    # must print nothing
```

In code, `rf_inspect::REMOTE_BUILT` is false in such a build. The test `no_remote_listener_without_the_feature` (`cargo test --release -p rf-app --test remote_inspect`) checks that a release build without the feature opens no listener with `RF_INSPECT=remote` or `lan`. `RF_INSPECT=0` keeps a debug build shut too.

### Pairing

A remote client must know the **pairing code**: six digits that the app shows in a small banner at the top of its screen and writes to the platform log. The banner keeps inside the window's safe area (`env(safe-area-inset-*)`), so a phone's status bar or Dynamic Island does not cover it. The log line is in `adb logcat -s renderfi` on Android (`scripts/remote_android.sh --code` prints it) and in the device log on iOS (`scripts/remote_ios.sh --code` prints it; the Console app and `build_ios.sh --log` show it too):

```text
Remote inspection over USB · code 418 207                                         (the banner, RF_INSPECT=remote)
On the computer run scripts/remote_ios.sh, then connect to 127.0.0.1:47815

Remote inspection over Wi-Fi · code 418 207                                       (the banner, RF_INSPECT=lan)
Connect to 192.168.1.20:47815

inspect: remote inspection on 127.0.0.1:47815, pairing code 418 207               (the log)
```

With `RF_INSPECT=remote` the address is `127.0.0.1`: the phone's own address. Only a port forwarded over USB reaches it, so you connect to `127.0.0.1` of the computer, after `scripts/remote_ios.sh` or `scripts/remote_android.sh` made the forward. The tools take the code with or without the space.

The banner is there while no remote client is attached. It takes no input. `rf_app::tools::pairing(&mut ui)` gives the address and the code to an app that wants to show them itself.

The code is never sent. Both sides prove that they know it:

```json
{"id":1,"method":"Inspector.pair","params":{"clientNonce":"9f2c..."}}
{"id":1,"result":{"serverNonce":"51ab...","app":"notes","protocolVersion":"0.1"}}
{"id":2,"method":"Inspector.attach","params":{"proof":"7d0e..."}}
{"id":2,"result":{"app":"notes","serverProof":"c41a...","session":"02bb..."}}
```

- A proof is HMAC-SHA256 with the code as the key, over a label and both nonces. The server's proof shows the client that the app knows the code too.
- A wrong proof gets one error, and the connection ends. After 5 wrong proofs the app makes a new code and refuses every pairing for 30 seconds. The wait doubles each time (at most 15 minutes).
- A code works once. After a client paired, the app makes a new code.
- The answer has a **session token** (128 random bits, hidden with a key made from the code and the nonces). The desktop tools keep it in the inspection folder (`remote-sessions.json`, for the user only). They use it for the next connections in place of the code, with the same kind of proof. It is good until the app ends.
- On the remote listener, `Inspector.attach` with the token of an endpoint file does nothing: only a proof attaches. On the local socket nothing changes.
- The other limits are those of the local socket: 5 seconds to attach, the line lengths, 16 connections.

**Over USB the code is needed too.** The listener of `RF_INSPECT=remote` is on the phone's own `127.0.0.1`. The USB forward reaches it, but so can every other app on the phone. The code keeps those out. You type it once per run of the app: the tools keep the session.

**What the pairing does not do.** The traffic is **not encrypted**. On a network that others can read (a shared Wi-Fi), somebody who records the pairing can try all million codes against the proof, find the session token, and then read and drive the app. So:

- Use **USB** when you can. Nothing goes over the air.
- Use `lan` only on a network you trust, and only in builds for development.
- TLS is not there yet (see [what is left](#what-is-left-for-remote-devices)).

### Android: over USB

```sh
# build, install and start with the listener (the script builds a release build: it needs the feature)
RF_INSPECT=remote scripts/build_android.sh showcase --device --run --features rf-app/remote-inspect
scripts/remote_android.sh --code            # adb forward tcp:47815 tcp:47815, and the pairing code from the log
rf-inspect-ui --connect 127.0.0.1:47815     # asks for the code
rf-inspect --connect 127.0.0.1:47815 profile --frames 120
```

`scripts/build_android.sh` and `scripts/build_ios.sh` build with the `release` profile, so the listener needs `--features rf-app/remote-inspect` there (or `--profile dev` for a debug build, which has it). Without one of the two the app starts, and the log has no line about remote inspection.

`scripts/remote_android.sh --start com.renderfi.showcase` also starts an installed app with `RF_INSPECT=remote` (the script puts the variable into the system property `debug.renderfi.env`, which rf-platform reads at the start) and prints the pairing code from the app's log. `--code` prints the code of an app that runs, `--serial` picks a device, `--port` and `--local` name other ports, `--remove` takes the forward away. Windows: `scripts\remote_android.cmd`, `scripts\remote_android.ps1`.

Keep the app in the foreground and the screen on while you inspect it: in the background it may stop answering.

The emulator works the same way. The manifest needs `INTERNET` (the one `build_android.sh` writes has it). Android's cleartext policy is for Java's HTTP stack; it does not touch this socket.

### iOS: over USB

On an iPhone or iPad, step by step (on a Mac, with the device connected by USB and unlocked):

1. Build, install and start the app with the listener. `build_ios.sh` makes a release build, so it needs the feature:
   `RF_INSPECT=remote scripts/build_ios.sh showcase --device --run --features rf-app/remote-inspect`
2. Keep the app **in the foreground** and the phone **unlocked**. iOS suspends an app in the background, and then nothing answers on the port.
3. Forward the port and get the code: `scripts/remote_ios.sh --code`. It runs `iproxy 47815:47815` until Ctrl+C, and prints the pairing code from the device log. An app that started before wrote its line already, and the device log streams only new lines: then use `scripts/remote_ios.sh --start com.renderfi.showcase`, which starts the app again with `RF_INSPECT=remote` and prints its code. Or read the code from the banner at the top of the app's screen.
4. In another terminal: `rf-inspect-ui --connect 127.0.0.1:47815`. It asks for the code (`418 207` or `418207`), and says where it is shown.

What the banner says, and where to connect:

| `RF_INSPECT` | the banner | connect to |
|---|---|---|
| `remote` (USB) | `Remote inspection over USB · code 418 207` / `On the computer run scripts/remote_ios.sh, then connect to 127.0.0.1:47815` | `127.0.0.1:47815` on the computer, while `scripts/remote_ios.sh` runs |
| `lan` (Wi-Fi) | `Remote inspection over Wi-Fi · code 418 207` / `Connect to 192.168.1.20:47815` | that address, from a computer on the same network |

```sh
RF_INSPECT=remote scripts/build_ios.sh showcase --device --run --features rf-app/remote-inspect
scripts/remote_ios.sh --code                 # iproxy 47815:47815, and the pairing code from the device log
rf-inspect-ui --connect 127.0.0.1:47815      # asks for the code
```

`iproxy` and `idevicesyslog` come with libimobiledevice (`brew install libimobiledevice`). They talk to `usbmuxd`, which macOS runs. `xcrun devicectl` installs and starts apps, but it forwards no ports and shows no device log. On iOS the developer notes of rf-app (such as the pairing line) go to the unified system log as well as to stderr, because an app started without a console has no stderr. In the **simulator** the app shares the Mac's network: connect to `127.0.0.1:47815` with no forward; `scripts/remote_ios.sh --sim --code` prints the code from the simulator's log.

### When nothing answers

`rf-inspect-ui` and `rf-inspect` say "Nothing answered on the device's port 47815" when the connection is refused, or when the forward takes it and the device ends it at once (iproxy and adb forward do that when nothing listens on the device: the system's own text is "connection reset by peer"). Then check:

- the app runs in the foreground, and the phone is unlocked (iOS suspends apps in the background);
- the app was started with `RF_INSPECT=remote` and built with the feature `remote-inspect` (or as a debug build);
- its log shows `inspect: remote inspection on ..., pairing code ...` (`scripts/remote_ios.sh --code`, `scripts/remote_android.sh --code`);
- the forward runs (`scripts/remote_ios.sh`, `scripts/remote_android.sh`).

With `RF_INSPECT=connect` it is the app that says what went wrong: see the table of errors in [Wi-Fi: the app dials the desktop tool](#wi-fi-the-app-dials-the-desktop-tool). When `rf-inspect-ui --listen` shows nothing at all, the app does not reach the computer: check the banner of the app, the firewall of the computer (macOS asks once), and that both are on the same network.

### Over Wi-Fi, the app listening

The easy way over Wi-Fi is the other one: [the app dials the desktop tool](#wi-fi-the-app-dials-the-desktop-tool). With `RF_INSPECT=lan` the app listens on its Wi-Fi address instead, and you type the address and the code:

```sh
RF_INSPECT=lan scripts/build_android.sh showcase --device --run --features rf-app/remote-inspect
rf-inspect-ui --connect 192.168.1.20:47815   # the address is in the banner and in the log
```

- There is no discovery: type the address that the banner shows.
- **iOS** asks the user for the local network permission. The app's `Info.plist` needs `NSLocalNetworkUsageDescription` (a text that says why): `scripts/build_ios.sh` writes it when `RF_INSPECT` has `lan` at build time. `NSBonjourServices` is needed only for discovery, which is not there yet. This path was not run on a device yet: when no client gets through, use USB.
- A peer must have an address of the local network (private, link-local or loopback). A client from the internet is refused.
- **Android** needs `INTERNET`. Many guest and company networks stop devices from reaching each other: use USB there.

### The profiler stream

A client asks for the app's trace records with `Profiler.enable`. From then on the app sends `Profiler.data` events to that connection:

```json
{"id":7,"method":"Profiler.enable","params":{"interval":100}}
{"id":7,"result":{"enabled":true,"interval":100,"zones":true,"minZoneMicros":0,"buffer":4194304}}
{"method":"Profiler.data","params":{"seq":1,"firstName":1,"names":["frame","layout"],"records":412,"dropped":0,"data":"..."}}
```

- `data` is a compact binary packet in base64: per lane (a thread, the GPU) the new zones, counters, events and frame marks, with times as small differences (`rf_trace::stream` has the layout). A record takes 6 to 7 bytes in place of 24. There is no other compression.
- `names` are the zone and counter names that are new since the last event. `firstName` is the id of the first one.
- **Rate.** The app gathers records each turn of its loop and sends at most one event per `interval` (milliseconds, default 100). `zones: false` sends frames, counters and events only. `minZoneMicros` leaves out shorter zones below the top level.
- **Backpressure.** Each subscriber has a ring of packets on the device (`buffer` bytes, default 4 MiB). While the connection is slow, packets wait there. When the ring is full the oldest go, and the next event says how many records were dropped (`dropped`). The app never blocks, and its memory has a bound.
- **No client, no work.** Tracing is on only while a subscriber (or the profiler in the app) wants it. With no subscriber the app records nothing and the server polls nothing (`Server::profile_polls` stays 0; the test `the_profiler_stream_costs_nothing_without_a_subscriber` checks it). While a client is subscribed, an idle app's loop turns up to once per interval, as with the profiler open in the app.

| Method | Parameters | What it does |
|---|---|---|
| `Inspector.pair` | clientNonce, sessionId? | The first call on the remote listener: 16 random bytes as hex. Returns `serverNonce`, `app`, `protocolVersion`. `sessionId` asks to use a kept session token in place of the code. |
| `Profiler.enable` | interval?, zones?, minZoneMicros?, buffer? | Send `Profiler.data` events to this connection (see above). Returns the settings in use. |
| `Profiler.disable` | | Stop them. Tracing goes off when nobody else wants it. |
| `Profiler.getState` | | `tracing` (records are made now), `subscribers`, `polls`. |
| `Profiler.getFrames` | slowest?, limit? | The last 32 frames that did work, with what caused each: the list changes (path, rows put in, taken out and moved, `markup`: the file and line of the row markup, nodes made and gone, ms) and the rounds of signal writes (the first signal, bindings set again). With the style, layout and text times of the frame and a `text` form (`Ui::frame_report`). `slowest: true` puts the slowest first. Works without the stream (tracing need not be on). |

| Event | When |
|---|---|
| `Profiler.data` | New trace records (after `Profiler.enable`): `seq`, `firstName`, `names`, `records`, `dropped`, `data`. |

### The desktop tools

- `rf-inspect-ui --connect HOST:PORT [--code 418207] [--profiler]`: the inspector panel, and under the app's picture the **profiler** (the Profiler button, or `--profiler`): the same viewer as in the app, with its frame gaps, frame bars, flame chart, zone table, counters, Pause, Save, Load and Export JSON (Chrome trace events, for Perfetto). It asks the app for the stream only while the profiler is on show: an app that is only inspected records nothing.
- `rf-inspect --connect HOST:PORT [--code 418207] <command>`: every command of the command-line tool.
- `rf-inspect-ui --listen [PORT] [--key KEY] [--profiler]` and `rf-inspect --listen [PORT] [--key KEY] <command>`: the apps dial the tool ([Wi-Fi: the app dials the desktop tool](#wi-fi-the-app-dials-the-desktop-tool)).
- `rf-inspect profile [--frames N] [--seconds S] [--no-zones] [--save file.rftrace]`: frame times and the zones that take the most time, as text or with `--json`. `--save` writes a capture that the profiler's **Load** reads. It works on local apps too.

Without `--code` a tool asks for the code on the terminal, and says where the app shows it. After one pairing it uses the session it kept, and needs the code again only when the app started again. A script gives `--code`.

What `profile` prints (here for the modeler on the headless platform, where the loop turns once per 50 ms for the stream and draws nothing; with `--connect HOST:PORT` the output has the same form):

```text
$ rf-inspect profile --frames 60
60 frames: mean 50.15 ms (20 fps), median 50.14 ms, slowest 50.80 ms (frame 0)
  total ms    count    mean ms     max ms  zone
   3034.56       61     49.747     50.064  loop.wait
     17.30       61      0.284      0.510  frame
      1.59       61      0.026      0.309  ui.update
      1.40       61      0.023      0.048  widgets.frame
      0.88       61      0.014      0.300  ui.apply
counter nodes: 1048 (61 samples)
counter frame work ms: 0.300573 (61 samples)
```

The app's picture (`Page.captureFrame`) is drawn by the CPU renderer. A phone build without the feature `cpu-renderer` has no picture: the bar says so, and the panel and the profiler work without it.

From Rust: `rf_inspect::Client::connect_device(address, code, ask)` (it keeps the session) and `Client::connect_remote(address, &auth)`; `rf_inspect::AppListener` (the desktop side of `RF_INSPECT=connect`) and `ServerOptions::connect` (the app's side); `rf_trace::Collector::remote(seconds)` with `feed`; `rf_profiler::Profiler::set_remote` with `feed`; `rf_inspect_ui::Viewer` puts them together, and `rf_inspect_ui::Hub` holds the viewers of the apps that dialed in.

The tests of the dialing run headless, in one process: `cargo test --release -p rf-inspect --test dial` (the right and a wrong key, dialing again after the desktop tool restarts, several apps, the key not on the wire) and `cargo test --release -p rf-inspect-ui --test hub`. Not tested here: a real phone on a real Wi-Fi, the iOS local network prompt, the macOS firewall prompt.

### What is left for remote devices

- **Discovery** on the local network (DNS-SD): the scripts pass the address of `rf-inspect-ui --listen`; by hand it is typed.
- **TLS**, or another encrypted channel with a key agreed from the pairing code.
- **Perfetto export** of a remote capture straight from the stream (today: `profile --save`, then Load and Export JSON in the profiler).
- The memory tab of the remote profiler, keys over the picture, GPU render targets in the picture.

## Parts of native widgets

A native widget draws its insides itself: a data grid draws its rows, a code editor its lines, the timeline its keys. To the node tree it is one node. So each such widget also describes its insides as **parts** for tools. A part has a kind (`row`, `cell`, `key`, `port`), an id, a label, a rectangle, states (selected, hover, focused, disabled), properties and the CSS variables that style it.

In code these are **regions**: `ui.regions(node)`, `Region`, `NativeWidget::set_region`, and in C `rfDumpRegions` and `rfSetRegionProperty`. The word "part" in code is only the `::part()` node of a component, as on the web. The inspector, `rf-inspect` and the protocol still show regions under the word "parts".

Parts cost nothing while no tool looks: the widget makes them only when a tool asks, never in a frame.

**In the inspector**, parts show in the element tree under their widget, in italics and marked `part`. The row under the pointer marks the part's rectangle in the app, and the pick (Ctrl+Shift+C) selects the part under the pointer, not only the widget.

The pick gets the deepest thing at the point. Some widgets with parts also have real nodes inside them: the switches and dropdowns of a timeline row, the widgets of a data grid's template cells. A part can say that it holds such nodes. Then they show in the tree under the part (a timeline `layer` part has its `switch`, `mode`, `track-matte` and `parent` parts, each with its real node), and a pick on one of them gets the node, not the part. On a child node of a native widget the pick always gets the node (the widget paints under its children). In a part host, for a real node that no part holds, the rectangles decide: the node wins when it is smaller than the deepest part at the point (a checkbox in a row), the part wins when it is as small or smaller (a key drawn on a lane). With a part selected:

- **Props** lists its properties. The editable ones are text fields: Enter changes the part through its widget, as a user's change. So the app's undo has it (the timeline's keys, the modeler's objects).
- **Styles** lists the CSS variables of the part (`--rf-grid-row-height`, `--tl-key`) with their values. Each one is a field, and a change goes to the rule that sets the variable, as any other live edit. The widget's own rules follow.
- **Access** shows the screen reader's node for the part, when there is one.
- **Layout** and **Computed** show the rectangle and the variables.

In the [layout editor](editing-layouts.md) a part can be selected and its properties changed. It cannot be moved, wrapped or deleted: it is not markup. The panel says so.

**A part id** is the node id and the part's path, the `kind:id` of each part from the top: `4294967338/row:12/cell:3`.

**A part selector** finds parts. Put a node selector, `>>`, and the part selector:

```text
timeline >> key                          every key of the timeline
timeline >> key[layer=2][time=12]        a property's value (numbers compare as numbers: 12 is 12.0)
timeline >> lane[property=Position] key  a key somewhere inside a lane
data-grid >> row:selected cell#3         a state, and an id
node-graph >> edge[from=noise.out]       a wire of a node graph, by a property
code-editor >> line[text~=fn main]       ~= contains, ^= starts with, $= ends with
chart >> point[y>=100][y<200]            = != < <= > >=
*[label="Scale X"]                       any kind; a quoted value may have spaces
key[ease-out]                            the property is there
row:not-selected                         the state is off
```

The names in `[...]` are property names, and also `id`, `label` and `kind`. States are `selected`, `hover`, `focused`, `disabled` and `enabled`. Without `>>` the part selector looks in every widget.

```sh
rf-inspect tree 3                                     # parts show with a ~ before them
rf-inspect find 'timeline >> key[layer=2][time=12]'   # parts with their part ids
rf-inspect parts '#timeline'                          # every part, with properties and variables
rf-inspect parts 4294967338/layer:2/lane:0/key:5      # one part
rf-inspect click 'timeline >> key[layer=2][time=12]'  # a click at the part's middle
rf-inspect set-part 'timeline >> key[layer=2][time=12]' time 15
rf-inspect highlight 'data-grid >> row#40'
```

`click` on a part fails when the part is not in view or something covers it. A widget made of nodes by app code, such as the timeline, is a *part host*: it gives its parts in its own frame. A remote call waits for that frame (at most 2 seconds), so it sees the parts as they are now.

What each widget describes:

| Widget | Parts |
|---|---|
| Timeline | `ruler`, `playhead` (frame), `work-area` (start, end), `marker` (time), `layer` (start and the switches visible, audible, solo, locked, shy) with the parts of its row that hold their real nodes (`switch` (on) for each switch, `label`, `number`, `twirl`, `icon`, `name`, and for a layer `mode`, `preserve-transparency`, `track-matte`, `pick-whip`, `parent`; `meter` for a clip), `bar`, `waveform`, `film-strip` and `lane` parts, `key` in each lane (time, value, ease-in, ease-out), and in the graph editor `graph` > `curve` > `key`, `handle` |
| Data grid | `header` cells, `row` and `cell` parts in view (value; a template cell holds its real node), the selection, the cell `editor` |
| Code editor | `gutter`, `line` parts in view, `caret`, `selection`, `fold`, `diagnostic`, `minimap`, `completion` |
| Node graph (rf-nodegraph) | `edge` (from, to, animated). The nodes and ports are real nodes of the tree |
| Charts | `series`, `point` (in view), `axis`, `legend` |
| Modeler 3D view | `camera`, `object` (position, rotation, scale, visible, name), the edit-mode `selection`, `gizmo` > `handle` |
| Any other native widget | the nodes it gives screen readers (`NativeWidget::access`) |

Properties in brackets can be changed. How a widget describes its parts: [native-widgets.md](native-widgets.md#parts-for-tools).

## An AI agent drives an app

An agent needs no pixels for most work. `snapshot` gives the UI as text, with a `ref` for every element; `click`, `type` and `wait` act on it; `styles` and `set-rule` change the look; `screenshot` is there for the cases that need a picture.

```text
$ RF_MODE=debug ./notes &
inspect: notes (pid 48213) can be inspected: rf-inspect --pid 48213 tree

$ rf-inspect snapshot
- textbox "Note" [ref=4294967300]
- switch "Shout" [unchecked] [ref=4294967301]
- list
  - text "0 note(s)" [ref=4294967306]

$ rf-inspect type 'Buy milk' role=textbox name=Note
ok
$ rf-inspect press Enter
ok
$ rf-inspect wait textContains='1 note' visible 2000
ok: 1 found, id=4294967306

$ rf-inspect styles role=textbox
element.style {    /* node:4294967300 */
}
.field {    /* notes.css:12  rule:markup:100000000:3 */
  padding: 4 8;
  border-radius: 4;
}
$ rf-inspect set-rule rule:markup:100000000:3 border-radius 8
ok: edit 1
$ rf-inspect screenshot after.png role=textbox
after.png: 320x28 pixels, 35894 bytes
$ rf-inspect diff
/* notes.css:12 */
.field {
-  border-radius: 4;
+  border-radius: 8;
}
```

The loop for an agent:

1. `rf-inspect snapshot` (or `tree`): read what is there.
2. Act by role and name (`click role=button name=Save`), not by coordinates. Names survive layout changes. Inside a native widget, act on its parts: `click 'timeline >> key[time=12]'`, `set-part ... time 15`.
3. `rf-inspect wait ...` for the result instead of sleeping. The app keeps running while the call waits.
4. Read again. When something is wrong with the look, `styles` shows which rule wins and where it is written; try the fix with `set-rule`, look at it with `screenshot`, then write the lines of `rf-inspect diff` into the file it names.

## The protocol

One JSON message per line. A request has an `id`, a `method` and `params`; the answer has the same `id` and a `result` or an `error` (`code`, `message`). Events have a `method` and `params` and no `id`.

```json
{"id":1,"method":"Inspector.attach","params":{"token":"3f0c..."}}
{"id":1,"result":{"app":"notes","pid":48213,"mode":"debug","protocolVersion":"0.1","viewport":[420,320]}}
{"id":2,"method":"DOM.querySelector","params":{"selector":"#note"}}
{"id":2,"result":{"nodeId":4294967300}}
{"method":"DOM.documentUpdated","params":{}}
```

**It is not the Chrome DevTools Protocol.** The names and shapes follow it where they fit, because people and AI models know them (`DOM.getDocument`, `CSS.getMatchedStylesForNode`, `Input.dispatchMouseEvent`, `Page.captureScreenshot`). But there is no JavaScript, the nodes are renderfi nodes, and Chrome's tools cannot connect.

**Finding an app.** An app that serves the protocol writes `<pid>.json` into the inspection folder: `$RF_INSPECT_DIR`, else `$XDG_RUNTIME_DIR/renderfi-inspect`, else `renderfi-inspect-<user>` in the temp folder (`%LOCALAPPDATA%\renderfi\inspect` on Windows). The file has the app's name, mode, address and a random token. The address is a Unix socket in that folder (only you can open the folder), or TCP on 127.0.0.1 with a free port (Windows, or `RF_INSPECT=tcp`).

**Who may connect.** The first request of a connection must be `Inspector.attach` with the token from the file. Anything else gets one error and the connection is closed: a wrong token, another method, or text that is no JSON. The token is new each time the app starts. A client has 5 seconds to show it, the first line may be 4 KiB long and later lines 8 MiB, and 16 clients can be connected at a time. The socket never listens on a network address, and the tools ignore an endpoint file that names another computer. The inspection folder must be your own (not a link, closed to other users), else the app does not serve the protocol.

**Threads.** The socket threads only move text. Every request is answered on the UI thread, between frames, in the order it came. Input (`Input.*`, `Renderfi.click`...) goes through the app's own event path, and its answer comes after the app handled it, so the next request sees the result. `Renderfi.waitFor` does not block: the app keeps drawing frames while the client waits.

**Node ids** are the 64-bit node handles as whole numbers (`4294967300`). They are exact in JSON as written here; a client must not read them as floating point numbers. A destroyed node's id is never used again.

**Style ids** name what a style method changes: `node:<nodeId>` is the node's own style, `rule:<stylesheet>:<index>` a rule. `CSS.getMatchedStylesForNode` gives them.

**Locator parameters** (`<locator>` below): one of `selector`, `role`, `text`, `textContains`, `id`, `nodeId`; narrowed by `name`, `nameContains`, `hasText`, `visible`, `enabled` and `nth`.

### Methods

| Method | Parameters | What it does |
|---|---|---|
| `Inspector.attach` | token, or proof | The first call of a connection: the token of the endpoint file. Returns app, pid, mode, protocolVersion, viewport. On the remote listener it comes after `Inspector.pair` and has the `proof` of the pairing code; the answer also has `serverProof` and, after a pairing with the code, `session` ([Pairing](#pairing)). |
| `Inspector.getInfo` | | The same data again, with the node count. |
| `Inspector.getMethods` | | This list, from the app itself. |
| `DOM.enable`, `DOM.disable` | | Turn the DOM events on or off for this connection. |
| `DOM.getDocument` | depth?, parts? | The root node with its children down to depth (default 2, -1 for all). The parts of native widgets are children too, with `virtual: true` and a part id as `nodeId` (`parts: false` leaves them out). |
| `DOM.describeNode` | nodeId, depth?, parts? | One node: type, attributes, child count, bounds, source position. With a part id as `nodeId`: the part. |
| `DOM.requestChildNodes` | nodeId, depth?, parts? | The children of a node or of a part. |
| `DOM.querySelector` | selector, nodeId? | The first node a CSS selector matches (nodeId 0: none). |
| `DOM.querySelectorAll` | selector, nodeId? | All nodes it matches, in tree order. |
| `DOM.getAttributes` | nodeId | The properties set on the node that are not styles: `[name, value, ...]`. |
| `DOM.setAttributeValue` | nodeId, name, value, thisNode? | Set a property. A text with a language key (while a language is on show) changes the key's text in that language, for every node with the key. `thisNode` true: only this node, its key attribute goes. |
| `DOM.removeAttribute` | nodeId, name | Reset a property to its default. |
| `DOM.getBoxModel` | nodeId | content, padding, border and margin as quads of 8 numbers, width, height, and the edge widths. |
| `DOM.getNodeForLocation` | x, y | The deepest node or part at a point (also a node that takes no pointer input), by the rule of the pick (see [Parts](#parts-of-native-widgets)). For a part, `nodeId` is a part id, with `partId` and `ownerNodeId`. |
| `DOM.getSource` | nodeId | File, line, column and byte spans of the element and its attributes in markup. |
| `DOM.focus` | nodeId | Give a node the keyboard focus. |
| `DOM.scrollIntoViewIfNeeded` | nodeId | Scroll so that the node shows. |
| `CSS.enable`, `CSS.disable` | | Turn the CSS events on or off for this connection. |
| `CSS.getStyleSheets` | | The stylesheets in cascade order. |
| `CSS.getMatchedStylesForNode` | nodeId | `inlineStyle`, `matchedCSSRules` (weakest first) and `inherited`. Every property has `overridden`, `disabled`, `editId`, `originalValue`, `line`, `range` when they apply; every rule has `styleId`, `sourceURL`, `line`, `range`. |
| `CSS.getComputedStyleForNode` | nodeId | Every style property with its computed value. |
| `CSS.setProperty` | styleId, name, value, important? | A live edit: change or add a property. Returns `editId`. |
| `CSS.toggleProperty` | styleId, name, disabled | A live edit: switch a property off, or on again. |
| `CSS.setStyleText` | styleId, text | Replace all declarations with CSS text. |
| `CSS.addRule` | selector | Add an empty rule at the end of the cascade. Returns its `styleId`. |
| `CSS.getEdits` | | The live edits. |
| `CSS.revertEdit` | editId | Take one edit back. |
| `CSS.revertAll` | | Take all edits back. |
| `CSS.exportDiff` | | The edits as a CSS diff (`text`). |
| `Overlay.highlightNode` | nodeId or partId, highlightConfig? | Mark a node (or a part) in the app. `highlightConfig`: `showInfo`, `showBoxModel`, `showLayout`. |
| `Overlay.hideHighlight` | | Take the mark away. |
| `Overlay.setInspectMode` | mode | `searchForNode` starts picking, `none` ends it. |
| `Input.dispatchMouseEvent` | type, x, y, button?, modifiers?, deltaX?, deltaY? | `mousePressed`, `mouseReleased`, `mouseMoved` or `mouseWheel`. Modifiers: Alt 1, Ctrl 2, Meta 4, Shift 8. |
| `Input.dispatchKeyEvent` | type, key?, text?, modifiers? | `keyDown`, `keyUp` or `char`. |
| `Input.insertText` | text | Type text into the focused field. |
| `Page.captureScreenshot` | format?, scale?, clip?, nodeId? | A PNG in base64 (`data`), drawn by the CPU renderer. GPU render targets (3D views) are empty in it. It needs the feature `cpu-renderer` (of rf-app or rf-inspect); without it the method fails and says so. |
| `Page.getLayoutMetrics` | | The viewport size. |
| `Accessibility.getFullAXTree` | | The accessibility tree as a flat list. |
| `Accessibility.getPartialAXTree` | nodeId | The accessibility node of one node, and what is inside it. |
| `Renderfi.getTypes` | | All node types. |
| `Renderfi.describeType` | name | One type with its properties: kind, enum values, default, flags, category, doc. |
| `Renderfi.getProperties` | nodeId | Every property of a node with its value (reflection); `native` for a native widget. A text with a language key has `keyed`: `keyProperty`, `key`, `language`, `template` (null when the language does not have the key), `file`, `writable`, `placeholders`, and `args` (the names `text-args` passes). |
| `Renderfi.setProperty` | nodeId, name, value, thisNode? | Set a property (null resets it). A text with a language key: like `DOM.setAttributeValue`. |
| `Renderfi.snapshot` | nodeId?, all? | The UI as text: role, name, state and ref per element. |
| `Renderfi.dumpTree` | | The laid-out node tree as text. |
| `Renderfi.getSignals` | nodeId?, prefix?, search?, path? | The signals: `path`, `kind` (`value`, `list` or `computed`), `value`, `rows` of a list, and `readers`: who reads the signal (a property of a node with `nodeId`, `description` and `expression`, a computed signal, a watch). A computed signal has `expression`, `stale`, `reads` (what it reads), `runs` (how often it was computed) and `computedAt` (the UI time of the last time). `nodeId`: only the signals that node reads. `prefix`: paths that start with it. `search`: paths that have the text (any case). `path`: one signal; a list then has `items`, its rows as objects with `key` and the fields. |
| `Renderfi.dumpSignals` | | The signals as text: a line per signal with its value, and under it who reads it. |
| `Signals.getBindings` | nodeId | The data bindings of a node, in the order of its markup. `bindings`: `property`, `kind` (`path`, `two-way`, `expression`, `text`, `style`, `variable`), `expression`, `value`, `reads`, `writes` (of a two-way binding), `error`, and `file`, `line`, `column` in debug and editor mode. `handlers`: the `on-*` handlers that write a signal, with `property`, `expression`, `reads`, `writes` and the place. |
| `Signals.getReaders` | path | Who reads a signal: `nodes` (`nodeId`, `type`, `description`, `property`, `expression`) and `others` (computed signals, watches). |
| `Signals.setValue` | path, value or json | Write a signal through the normal write path, as one step; its readers follow at once. An object writes each field below the path, an array of objects replaces a list (a row's key is its `key` or `id` field, else its index). `json`: the same as JSON text. Returns `written` and `undo`. |
| `Signals.undo` | | Take the newest `Signals.setValue` back. `done` false: there was none. |
| `Signals.enable` | capacity? | Start the change log (the newest `capacity` writes, default 1000). Returns its state: `enabled`, `paused`, `capacity`, `next`, `dropped`, `count`, `undo`. |
| `Signals.disable` | | Stop the change log and forget it. |
| `Signals.pauseLog` | paused? | Stop recording (`paused` true, the default) and keep what is there, or record again. |
| `Signals.clearLog` | | Forget the writes in the log. |
| `Signals.getLog` | since?, path?, limit? | The writes with a `seq` of `since` or more, oldest first: `seq`, `time`, `path`, `old` and `new` (a list has `list`: what changed in its rows), and `source`: `kind` (`code`, `c-api`, `thread`, `handler`, `two-way`, `tool`, `renderfi`), with `nodeId`, `description`, `expression`, `property` and the place of a handler, and `nodeId` and `property` of a two-way binding. `path`: that signal and the paths below it. `limit`: the newest ones (default 500). And the state, as `Signals.enable` returns it. |
| `Overlay.highlightNodes` | nodeIds | Mark these nodes with a green outline, beside `Overlay.highlightNode`: the readers of a signal. An empty list takes the marks away. |
| `Renderfi.getBlockedActions` | | Actions of sandboxed documents that their policies dropped. |
| `Renderfi.find` | &lt;locator&gt; or x, y | Elements with nodeId, role, name, bounds, visible, enabled. A selector with `>>` finds parts (with `heldNodeIds`, the real nodes a part holds). With x and y: the deepest node or part at that point. |
| `Renderfi.getParts` | nodeId or partId | The parts inside a native widget or a part host: kind, id, label, bounds, states, properties (name, value, type, editable, choices), vars (name, value, styleId) and children. |
| `Renderfi.setPartProperty` | partId, name, value | Change an editable property of a part through its widget. `queued: true`: a part host makes the change at its next frame. |
| `Renderfi.click` | &lt;locator&gt; or x, y; button?, count?, modifiers? | Click as a user would. |
| `Renderfi.hover` | &lt;locator&gt; or x, y | Move the pointer over an element. |
| `Renderfi.type` | text, &lt;locator&gt;? | Type text, into the element when one is named (not by `text`). |
| `Renderfi.press` | key | A key with modifiers: `Ctrl+S`. |
| `Renderfi.scroll` | &lt;locator&gt; or x, y; deltaX?, deltaY? | Turn the wheel over an element. |
| `Renderfi.waitFor` | &lt;locator&gt;, state?, timeout? | Wait until an element is `visible` (default), `hidden`, `attached` or `detached`. Timeout in milliseconds (default 5000). |
| `Renderfi.getAncestors` | nodeId | The node and the nodes above it up to the root: `nodes` (`nodeId`, and `partId` when a part of a native widget holds the node), `attached`. |
| `Inspector.getVersions` | | Numbers that grow when something changes (`tree`, `props`, `style`, `pick`, `edit`, `parts`, `log`, `signals`), with `root`, `picked`, `pickedPart`, `pickMode`, `editing`. A remote inspector asks this to know when to ask again. |
| `Page.captureFrame` | scale?, since? | The UI as pixels for a remote tool: the box that changed since the frame `since`, or `unchanged: true` (then nothing is drawn). See [The inspector in its own program](#the-inspector-in-its-own-program). |

The animations ([The Animations tab](#the-animations-tab)). Times are seconds on the animation clock.

| Method | Parameters | What it does |
|---|---|---|
| `Animation.getAnimations` | nodeId?, subtree?, finished? | The transitions and keyframe animations: `id`, `nodeId`, `description`, `kind` (`transition` or `animation`), `name`, `properties`, `from`, `to`, `startTime`, `delay`, `duration`, `easing`, `curve`, `iterations` (null: infinite), `iteration`, `progress`, `currentTime`, `direction`, `fill`, `playState` (`running`, `paused`, `finished`), `source` (the rule that gives it: `styleId`, `selector`, `sourceURL`, `line`), `keyframesLine`; and the clock: `time`, `playbackRate`, `paused`. |
| `Animation.getPlaybackState` | | The clock: `time`, `playbackRate`, `paused`. |
| `Animation.pause` | paused? | Stop the clock (`paused` true, the default), or let it run again (false). |
| `Animation.setPlaybackRate` | playbackRate | How fast the clock runs: 1 is real time, 0.25 four times slower (0.01 to 16). |
| `Animation.seek` | time | Move the clock to a time (as `startTime`): every animation shows where it is then. |
| `Animation.replay` | nodeId? | Start the animations of a node (default: all) again from their beginning. |

The log ([The Console tab](#the-console-tab)).

| Method | Parameters | What it does |
|---|---|---|
| `Log.enable`, `Log.disable` | | Send `Log.entryAdded` events to this connection, or stop them. |
| `Log.getEntries` | since?, level?, text?, limit? | The kept lines after the line number `since`: `seq`, `level` (`error`, `warn`, `info`, `debug`), `source`, `text`, `time`, and `file`, `line`, `column` when the text names a place. `level`: that one and more serious. `text`: in the text or the source. `limit`: the newest ones. `next`: the newest line's number. |
| `Log.clear` | | Forget the kept lines. |

The languages ([themes-and-languages.md](themes-and-languages.md#change-a-text-while-the-app-runs)). In editor mode a change is a step of the layout editor, and `Editor.save` writes it to the language file. Outside editor mode only the running app changes.

| Method | Parameters | What it does |
|---|---|---|
| `Language.getLanguages` | | The loaded languages: `code`, `file` (null: given in code), `writable`, `keys`, `active`; and the `active` code. |
| `Language.getTable` | code?, search?, nodeId? | Every key of every language side by side: `key`, `values` (code to text), `missing` (the languages without the key), `used` (how many nodes use it), `placeholders`. `search` looks in keys and texts; `nodeId` keeps the keys that node and the nodes inside it use. |
| `Language.setTranslation` | key, text, code? | Give a key a text in a language (default: the one on show). Every node with the key shows it at once. Returns `code`, `key`, `file`, `writable`, `writeBack`, and `warning` when the text drops a placeholder that the markup passes. |
| `Language.getKeyUsage` | key | The nodes that use a key: `nodeId`, `property` (`text-key`, `label-key`...), `description`. |
| `Language.setLanguage` | code | Show another loaded language (null: none). |

Memory ([memory.md](memory.md)): where the app's memory goes and what grows.

| Method | Parameters | What it does |
|---|---|---|
| `Memory.getUsage` | text? | `total`, `entries` (`category`, `bytes`, `count`), `heap` when the app counts its allocations, `rows` with the `peak` of each category and its `change` since the first call, and `leakHints` (categories that only grew in the last idle samples). `text` true adds a summary. |
| `Memory.snapshot` | details? | Keep a snapshot: the usage with details (nodes by type, images by name, widgets by type). Returns `snapshotId`, `time`, `total`; `details` true adds the whole snapshot. The latest 16 are kept. |
| `Memory.getSnapshots` | | The snapshots kept. |
| `Memory.diff` | from?, to?, limit? | What changed from snapshot `from` (default: the latest) to `to` (default: now): `changes` (`category`, `key`, bytes and count before and after), the largest growth first, at most `limit` (100). |

The layout editor ([editing-layouts.md](editing-layouts.md)). These methods need editor mode: call `Editor.enable` first, or start the app with `RF_MODE=editor`. Each change is made in the running UI and in the text of the element's markup file, as one undo step. While the editor is on, `DOM.setAttributeValue`, `DOM.removeAttribute`, `Renderfi.setProperty`, and `CSS.setProperty`, `CSS.toggleProperty` and `CSS.setStyleText` of a node's own style (`node:<nodeId>`) write to the markup too, and changes of rules are undo steps.

| Method | Parameters | What it does |
|---|---|---|
| `Editor.enable` | | Start the editor: the app goes into editor mode, and the pointer in its window selects, resizes and moves elements. Returns the state. |
| `Editor.disable` | | End editing with the pointer. The app has the mode it had before. Changes and undo steps stay. |
| `Editor.getState` | | `enabled`, `mode`, `selection`, `undo` and `redo` (the names of the next steps), `dirty`, `notes`, `inserting`. |
| `Editor.select` | nodeIds | Select these nodes. |
| `Editor.getPalette` | | What can be inserted, from the type registry: `name`, `group`, `doc`, `markup`, and the type's own `properties` (kind, values, default, doc). |
| `Editor.getSource` | nodeId | The element as its file has it now: `file`, `path`, `writable`, `markup`, `attributes`. `editable` false: the node was made in code. |
| `Editor.getHandles` | nodeId? | The handles of a node (default: the selected one): `kind`, `side`, `rect`, and the point `x`, `y` to press. |
| `Editor.setStyle` | nodeId, name, value? | One property of the element's `style` attribute (no value: take it away). |
| `Editor.beginInsert` | markup | The next click in the app puts this markup there. |
| `Editor.cancel` | | End `Editor.beginInsert` without inserting. |
| `Editor.duplicate` | | A copy of each selected element right after it. |
| `Editor.diff` | | What a save would write: `files` (`file`, `path`, `writable`, `new`, `diff`), `notes` (changes with no file to go to), `text`. |
| `Editor.save` | file? | Write every changed file that can be written (markup, CSS and language files). `file`: the CSS file for new rules. Returns `saved` and `skipped` (file, reason). |
| `Editor.export` | file, path | Write one file as the editor has it to a path on disk. |
| `Editor.revert` | | Take back every change since the last save. |
| `Editor.undo`, `Editor.redo` | | One step back, or forward. `done` false: there was none. |
| `Editor.saveAsComponent` | nodeId, name, props?, file? | Make a markup component from an element: a new file, a `<link>` in the page, an instance in its place. Returns `nodeId` and `file`. |
| `DOM.moveTo` | nodeId or nodeIds, targetNodeId, insertBeforeNodeId? | Move elements into the target, before one of its children or to the end. The node ids stay. |
| `DOM.copyTo` | nodeId or nodeIds, targetNodeId, insertBeforeNodeId? | Like `DOM.moveTo`, but copies go there. Returns the copies. |
| `DOM.removeNode` | nodeId or nodeIds | Delete elements. |
| `DOM.insertMarkup` | targetNodeId, insertBeforeNodeId?, markup | Add one new element, indented like the elements beside it. Returns `nodeId`. |
| `DOM.wrapNodes` | nodeId or nodeIds, container? | Put elements that follow each other into a new container: `row`, `column` (default), `grid`, or an element type. |
| `DOM.unwrapNode` | nodeId | Put what is inside an element in its place and take the element away. |
| `CSS.extractClass` | nodeId, className | Make the rule `.className` from the element's `style` attribute. |

### Events

| Event | When |
|---|---|
| `DOM.documentUpdated` | A node was made, destroyed or moved (after `DOM.enable`). |
| `DOM.attributesChanged` | A property of some node changed (after `DOM.enable`). |
| `CSS.styleSheetChanged` | A stylesheet or a live edit changed (after `CSS.enable`). |
| `Overlay.inspectNodeRequested` | The user picked a node in inspect mode: `nodeId`, and `partId` when the pick was on a part. |
| `Log.entryAdded` | A log line (after `Log.enable`): the same fields as in `Log.getEntries`. |

Events say that something changed, not what: ask again for what you show.

## From Rust, without a socket

The same things are methods of `Ui`, and the protocol's agent can be called in the same process:

- `ui.mode()`, `ui.is_debug()`, `ui.is_editor()`, `ui.set_mode(mode)`;
- `ui.node_source(node)`: file, line, column and byte spans; `ui.set_source_positions(true)` keeps them in release mode too;
- `ui.matched_styles(node)`, `ui.computed_style(node)`, `ui.box_model(node)`, `ui.node_at(x, y)`;
- `ui.edit_style(&target, "color", EditChange::Set { .. })`, `ui.style_edits()`, `ui.revert_style_edit(id)`, `ui.style_edits_diff()`;
- `ui.set_highlight(Some(Highlight::new(node)))`;
- `ui.languages()`, `ui.set_translation(code, key, text)`, `ui.key_usage(key)`, `ui.language_key_of(node, "text")`;
- `ui.animations()`, `ui.animation_clock()`, `ui.set_animation_clock(rate, paused)`, `ui.seek_animations(time)`, `ui.replay_animations(node)`: the Animations tab;
- `renderfi::log::listen(|record| ...)` and `log_info!` ...: the log hook (`rf_inspect::logs::capture()` keeps the lines for the `Log` domain);
- `rf_inspect::Agent::new("app").call(&mut ui, "DOM.getDocument", &params)`: any protocol method. The inspector itself works only through this.
- `ui.load_markup_as(text, "page.rfml")`: markup the app read itself, with its file for source positions; `ui.markup_text(node)`, `ui.asset_file_path(path)`, `ui.set_marks(marks)`: what the layout editor (`rf-editor`) builds on.

## Problems

- **`rf-inspect-ui --connect 127.0.0.1:47815` cannot connect.** The app does not listen: start it with `RF_INSPECT=remote`, in a debug build or one with the feature `remote-inspect` (the build scripts for phones make release builds: add `--features rf-app/remote-inspect`). Its log then has the line `inspect: remote inspection on ...`. Or the port is not forwarded: `scripts/remote_android.sh`, `scripts/remote_ios.sh`. `inspect: no remote listener (...)` in the log says why the app could not listen (the port is taken: `RF_INSPECT_PORT`).
- **"wrong pairing code", then "too many wrong pairing codes".** The code changes after each pairing and after five wrong tries: read it again from the banner. After five wrong tries nobody pairs for 30 seconds.
- **`rf-inspect list` shows nothing.** The app runs in release mode: start it with `RF_MODE=debug` or `RF_INSPECT=1`. A release build also needs `Protocol::LocalOnlyInRelease` in its code (the modeler and vterm: start them with `--inspect`). Or the app has no tools: start it with `RF_TOOLS=1`, or add `rf_app::tools::install(&mut ui)`.
- **No file and line in Styles.** Source positions are kept only in debug and editor mode, and only for markup and CSS loaded after the mode was set. Rules given in code as text have a line and the stylesheet's name, but no file.
- **I changed a text and the app looks the same.** The element has a language key (`text-key="file.new"`): the text of the active language wins over `text`. The Props tab shows a line under the property, and `rf-inspect set` answers "ok, but it does not show" with the key and the language file. Change that line of the language file (it reloads live from a folder), or take the key away to see your text. Other causes: a menu item shows when its menu is open (an open menu follows the change at once); `Renderfi.getProperties` has `shadowedBy`, `shadowKey` and `shownValue` for such properties.
- **`rf-inspect click` works but the app does not react.** Sent input comes as events of the app's window, through the app's own event handling. If the app drops events it does not know, look at its loop. (Input the window system cannot send, such as a drop from another app, goes to the UI directly.)
- **Ctrl+Shift+C is taken by the app.** Change the keys: `rf_app::tools::with_inspector(&mut ui, |i, ui| { let options = rf_inspector::Options { pick_hotkey: Some(Hotkey::ctrl_shift('k')), ..i.tool.tool.options().clone() }; i.tool.tool.set_options(ui, options) })`.
- **A screenshot shows an empty 3D view.** Screenshots are drawn by the CPU renderer. Render targets that only the GPU fills are not in them.
