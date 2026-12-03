# Terminal

`rf-terminal` adds a `terminal` element: a full terminal (the emulation of `rf-term`: colors, the alternate screen, reflow, the kitty keyboard protocol, mouse reports, images in the kitty, iTerm2 and sixel protocols, links, selection) as a widget in any renderfi app and in every binding.

```toml
[dependencies]
rf-terminal = { path = "path/to/renderfi/crates/rf-terminal" }
```

Install the type once per `Ui`, before markup that uses it: `rf_terminal::install(&mut ui)`. From C it is `rfEnableTerminal(ctx)` (Python `ui.engine.types.enable_terminal()`); the C library has it in its `widgets` feature.

A terminal works in one of two modes:

| mode | markup | who carries the bytes |
|---|---|---|
| process | `<terminal command="bash" args="-l"/>` | the terminal: it runs the program on a pseudo terminal (Linux and macOS: a pty; Windows: ConPTY) |
| app | `<terminal id="t"/>` | the app: it writes what its transport received with `rf_terminal::write`, and sends the bytes of each `term.input` action. For an SSH client, a serial port, telnet, a container's exec stream, a remote debugger |

The web has no pseudo terminals: there a terminal with `command` shows an error and sends `term.error`. The app mode works on the web.

## In markup

```rust
// from: examples/terminal/src/lib.rs#page
/// A toolbar and two terminals side by side. The left one runs the user's
/// shell; the right one gets its bytes from the app.
pub const PAGE: &str = r##"
<box class="app">
  <box class="bar">
    <text class="title">Terminals</text>
    <text id="status" class="status">connecting</text>
  </box>
  <box class="panes">
    <terminal id="local" command="$SHELL" class="pane"/>
    <terminal id="remote" class="pane"/>
  </box>
</box>"##;

pub const CSS: &str = r#"
.app { flex-direction: column; width: 100%; height: 100%; background-color: #0e1014; }
.bar { flex-direction: row; gap: 12px; padding: 6px 10px; align-items: center; }
.title { color: #e6e6e6; font-weight: bold; }
.status { color: #8a93a3; }
.panes { flex-direction: row; flex-grow: 1; gap: 4px; min-height: 0; }
.pane { flex-grow: 1; flex-basis: 0; }
/* the remote terminal in other colors: only variables */
#remote { --rf-term-bg: #1b1626; --rf-term-cursor: #c792ea; }
"#;
```

| attribute | meaning |
|---|---|
| `command` | the program to run on a pseudo terminal. `$SHELL` is the user's shell (on Windows: PowerShell or `cmd.exe`). Empty: the app mode |
| `args` | the program's arguments, split like a shell does: `-c 'echo hi'` |
| `cwd` | the program's working directory; empty: the app's |
| `env` | variables for the program, `NAME=value` words: `LANG=C.UTF-8 'GREETING=hello there'`. Every program gets `TERM`, `COLORTERM=truecolor` and `TERM_PROGRAM` first |
| `scrollback` | lines of history (default 10000) |
| `word-chars` | characters that belong to a word for a double click, besides letters and digits |
| `open-links` | Ctrl+click on a link sends `term.link` (default on) |
| `clipboard-read` | programs may ask for the clipboard with OSC 52; the app answers `term.clipboard-read` (default off: a program could read secrets) |
| `clipboard-write` | programs may ask to set the clipboard with OSC 52: `term.clipboard-write` (default on) |

A change of `command`, `args`, `cwd` or `env` starts the program again.

Give the terminal a size with CSS (`flex-grow`, `height`): its rows and columns are what fits. With an auto height it keeps the rows it started with (24).

## The actions

Every terminal sends actions with the event `emit` (from C: `RF_ACTION_EMIT` from `rfNextAction`). Actions a key or a click makes come from `Ui::input`; actions the output makes (an answer to the program, the title) come after the update: `Ui::take_actions` in Rust (rf-app's windows and the C library collect them for you).

| action | payload | when |
|---|---|---|
| `term.input` | the bytes, as text | app mode: typed keys, pastes, mouse reports, and the answers the terminal gives the program (cursor position, device attributes, colors). Send them over your transport, in order |
| `term.resize` | `cols rows widthPx heightPx` | the size changed, and once at the start. App mode: tell the other side (SSH: window-change). A process gets the new size by itself |
| `term.title` | the title | the program set it (OSC 0 or 2) |
| `term.bell` | none | the program rang the bell |
| `term.link` | the URL | Ctrl+click on a link (OSC 8, or a URL in the text while Ctrl is held). Only `http`, `https`, `file` and `mailto` links. Open it if you want (`rf_terminal::links::open`) |
| `term.clipboard-write` | the text | a program asks to set the clipboard (OSC 52). Put it there if you agree |
| `term.primary-write` | the text | the same for the primary selection |
| `term.clipboard-read` | none | a program asks for the clipboard (only with `clipboard-read`). Answer with `rf_terminal::clipboard_reply(ui, node, Some(text))`, or `None` to refuse (C: `rfTerminalAnswerClipboard`). The program waits until then |
| `term.exit` | the exit status | process mode: the program ended (on Unix the wait status: the code is the status shifted right by 8) |
| `term.error` | why | process mode: the program could not start |

The names are constants in `rf_terminal::actions`.

## The app's transport (SSH and friends)

Without `command` the app is the transport. Three things connect it:

1. what the transport receives goes into the terminal: `rf_terminal::write(ui, node, &bytes)` (C: `rfTerminalWrite`). The bytes are parsed at the next update, at most about 12 ms of them per frame;
2. `term.input` actions: send their bytes to the other side;
3. `term.resize` actions: tell the other side the new size.

The example `examples/terminal` has a fake remote shell in the process (no network) behind such a link:

```rust
// from: examples/terminal/src/lib.rs#transport
/// The app's side of the remote terminal: the transport between the
/// widget and the other side. With SSH, `remote` is the session's channel.
pub struct Link {
    pub node: NodeId,
    pub remote: FakeRemote,
}

impl Link {
    /// What the widget sent: keys, pastes and answers go to the other
    /// side; a new size goes as a window change.
    pub fn actions(&mut self, actions: &[Action]) {
        for a in actions.iter().filter(|a| a.node == self.node && a.event == "emit") {
            let text = a.payload.as_str().unwrap_or_default();
            match &*a.name {
                // SSH: channel.write(text.as_bytes())
                actions::INPUT => self.remote.receive(text.as_bytes()),
                // SSH: channel.window_change(cols, rows, width_px, height_px)
                actions::RESIZE => {
                    let n: Vec<u32> = text.split(' ').filter_map(|v| v.parse().ok()).collect();
                    if let [cols, rows, ..] = n[..] {
                        self.remote.window_change(cols, rows);
                    }
                }
                _ => {}
            }
        }
    }

    /// What the other side sent goes into the widget. With SSH the bytes
    /// come on a reader thread: it queues them and wakes the loop, and
    /// the loop calls this. They show at the next frame.
    pub fn receive(&mut self, ui: &mut Ui) {
        let bytes = self.remote.take_output();
        if !bytes.is_empty() {
            rf_terminal::write(ui, self.node, &bytes);
        }
    }
}
```

With an SSH library the link is the session's channel: `term.input` goes to `channel.write`, `term.resize` to the window-change request, and a reader thread puts what the channel reads into a queue, wakes the loop (`Ui::wake_callback`, or rf-platform's waker) and the loop calls `rf_terminal::write`. Never call `write` from the reader thread: it is an owner-thread call. `examples/ssh-client` is such a client, on a real SSH library; it is the only sample with dependencies from crates.io, so it is a separate Cargo project.

Run the example: `cargo run --release -p terminal-demo` (your shell on the left, the fake remote on the right).

The same in Python, with the place where paramiko would plug in:

```python
# from: examples/python/terminal.py#py-terminal
def pump(ui, term, remote):
    """One turn of the app's loop: the update, then the terminal's actions
    go to the remote and its answer goes into the terminal."""
    ui.update(W, H)
    while (a := ui.next_action()) is not None:
        if a.event != rf.RF_ACTION_EMIT or a.node != term.handle:
            continue
        name, payload = text(a.name, a.nameLength), rf.from_value(a.payload)
        if name == "term.input":
            remote.send(payload.encode())  # paramiko: channel.send(payload)
        elif name == "term.resize":
            cols, rows, _, _ = map(int, payload.split())
            remote.resize(cols, rows)  # paramiko: channel.resize_pty(cols, rows)
    # paramiko: data = channel.recv(65536) on a reader thread; the loop takes it here
    data = remote.recv()
    if data:
        term.terminal.write(data)  # rfTerminalWrite: shown at the next update


def run_session(ui):
    ui.engine.types.enable_terminal()  # rfEnableTerminal
    ui.set_root(ui.load_markup('<box><terminal id="remote" style="width: 640px; height: 360px"/></box>'))
    term = ui.get_node_by_id("remote")
    remote = FakeRemote()  # paramiko: client.connect(...); channel = client.invoke_shell()
    for _ in range(3):
        pump(ui, term, remote)
    term.focus()
    for line in ("echo hello from python", "size"):
        ui.input(rf.RfInputEvent(type=rf.RF_INPUT_TEXT, text=line))  # the binding fills textLength
        ui.input(rf.RfInputEvent(type=rf.RF_INPUT_KEY_DOWN, key=rf.RF_KEY_ENTER))
        for _ in range(3):
            pump(ui, term, remote)
    return term
```

## The functions

| Rust | C | what it does |
|---|---|---|
| `rf_terminal::install(ui)` | `rfEnableTerminal` | registers the type, its look and the hook that runs terminals |
| `rf_terminal::write(ui, node, bytes)` | `rfTerminalWrite` | bytes the transport received |
| `rf_terminal::send_input(ui, node, bytes)` | `rfTerminalSendInput` | bytes to the program as if typed (a Run button): to the pty, or a `term.input` action |
| `rf_terminal::clipboard_reply(ui, node, text)` | `rfTerminalAnswerClipboard` | the answer to `term.clipboard-read` |
| `rf_terminal::info(ui, node)` | `rfTerminalGetInfo` | the mode, the size in cells and pixels, whether the program runs, its exit status and process id |
| `rf_terminal::text(ui, node)` | `rfTerminalGetText` | the rows in view as text (for tests and screen readers) |
| `rf_terminal::find(ui, node, text, how)` | `rfTerminalFind` | find text in the history and the screen, select it and scroll to it |
| `rf_terminal::with_session(ui, node, f)` | none | the rf-term screen, the view and the selection, for anything else |
| `rf_terminal::key(ui, node, key, mods, action)` | none | a key with all the kitty protocol can report (modifier keys, repeats), for apps that read the platform's keys themselves |

The bindings have the C functions as methods of the node's `terminal` part: `node.terminal.write(data)` in Python, C++, Swift, AngelScript and TypeScript.

## Input

The terminal is a native widget: the engine gives it the keys, the text, the mouse and the focus, and keeps its rules for it (`disabled`, `inert`, the pointer capture).

- Keys go to the program in the legacy xterm encoding, or in the kitty keyboard protocol when the program asks for it (Escape and Ctrl+I are then unambiguous; with "report event types" repeats and releases are sent too). renderfi's own key events have no modifier keys: an app that reads the platform's keys itself can give them with `rf_terminal::key`, as `apps/vterm` does.
- Tab goes to the program (completion), as in every terminal. Ctrl+Tab and Ctrl+Shift+Tab leave the terminal.
- Copy and paste: Ctrl+Shift+C and Ctrl+Shift+V (and Shift+Insert), because Ctrl+C and Ctrl+V are the program's. With the Mac keys (`EditKeys::Mac`) Cmd+C and Cmd+V copy and paste. A paste is bracketed when the program asks (`CSI ? 2004 h`). The copy and the paste go through the UI's clipboard requests (rf-app serves them).
- The mouse: a drag selects, a double click a word, a triple click a line, Alt+drag a rectangle, Shift+click extends. When the program asks for the mouse the presses go to it, unless Shift is held. The middle button pastes the primary selection. The wheel scrolls the history (or goes to the program).
- The input method's text shows at the cursor, and its window opens there.
- Drops: files are typed as their paths, quoted for the shell; text as a paste.

## CSS

The look is CSS on the `terminal` element. The default is the stylesheet `rf_terminal::STYLE` (named `rf-terminal`); your sheets come after it.

| CSS | meaning |
|---|---|
| `font-family`, `font-size` | the cells' font. The cell is the advance of `M` and the font's line height, rounded to device pixels |
| `--rf-term-font-family`, `--rf-term-font-size` | the same, the size in points (px = pt * 96 / 72); they win over the two above |
| `padding`, `border`, `border-radius` | the box around the cells |
| `--rf-term-bg`, `--rf-term-fg` | the default background and text |
| `--rf-term-ansi-0` .. `--rf-term-ansi-15` | the 16 colors: black, red, green, yellow, blue, magenta, cyan, white, then the bright ones. The 256-color and truecolor values are computed |
| `--rf-term-cursor`, `--rf-term-cursor-text` | the cursor and the character in a block cursor |
| `--rf-term-cursor-style` | `block`, `bar` or `underline`, until the program sets a shape |
| `--rf-term-selection-bg`, `--rf-term-selection-fg` | the selection (`none`: selected text keeps its color) |
| `--rf-term-scrollbar`, `--rf-term-scrollbar-width` | the scroll bar, shown while the view is scrolled into the history |

A variable can be set anywhere above the terminal (`:root`, a theme class). A change of the variables or the font is read at the next frame.

## Performance

The screen is renderfi nodes, one row of nodes per line ([`crates/rf-terminal/src/view.rs`](../../crates/rf-terminal/src/view.rs)). Before each update the terminal parses the output that arrived and rebuilds only the rows whose cells changed; the other rows keep their nodes and their piece of the display list. A frame parses at most about 12 ms of output and asks for another frame for the rest, so `cat` of a big file scrolls smoothly and keys still work. An idle terminal does nothing: no timer runs unless the cursor blinks, and the pty's reader thread wakes the loop only when output arrives.

## Limits

- One process per terminal; no tabs or splits (put several terminals in your layout).
- The web has no process mode.
- In app mode an old X10 mouse report past column 95 is not sent (its bytes are not text); programs today ask for SGR reports.
- Screen readers read the rows as text (`rf_terminal::update_access`, the widget's description); there is no review cursor.

## Tests

The tests run without a window: `cargo test --release -p rf-terminal` (both modes; the process mode runs `sh` on a pty on Linux and macOS), `cargo test --release -p terminal-demo` (the fake remote), `python3 examples/python/terminal.py` (the app mode from Python), and `apps/vterm`'s tests for the session under the widget.
