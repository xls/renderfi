//! The terminal widget in an app (docs/guide/terminal.md).
//!
//! - a local shell: `<terminal command="$SHELL">`, the widget runs it on a
//!   pty;
//! - a "remote" terminal: `<terminal>` without a command. The app carries
//!   the bytes, the way an SSH client does: what the widget sends
//!   (`term.input`, `term.resize`) goes to the other side, what the other
//!   side sends goes into the widget (`rf_terminal::write`).
//!
//! The other side here is [`FakeRemote`]: a tiny line-based shell in this
//! process, so the example needs no network and no server. An SSH library
//! takes its place in a real app (`examples/ssh-client`).

use renderfi::{Action, NodeId, Ui};
use rf_terminal::actions;

// region: page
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
// endregion

/// Build the page. `local`: with the local shell (tests leave it out, so
/// they start no shell of the user).
pub fn build(ui: &mut Ui, local: bool) -> (Option<NodeId>, NodeId) {
    rf_terminal::install(ui).expect("the terminal type");
    ui.set_stylesheet("demo", CSS).expect("demo.css");
    let page = if local { PAGE.to_string() } else { PAGE.replace(r#"<terminal id="local" command="$SHELL" class="pane"/>"#, "") };
    let root = ui.load_markup(&page).expect("the page");
    ui.set_root(root).expect("root");
    (ui.find("local"), ui.find("remote").expect("#remote"))
}

// region: transport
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
// endregion

/// A tiny shell on "the other side": it echoes what is typed, edits the
/// line (Backspace, Ctrl+C, Ctrl+U) and runs a few commands. It talks only
/// bytes, as a remote host behind SSH or telnet does.
pub struct FakeRemote {
    line: String,
    out: Vec<u8>,
    size: (u32, u32),
    /// An escape sequence of a key is being skipped (arrows: no history here).
    escape: u8,
    pub closed: bool,
}

const PROMPT: &str = "\x1b[1;35mdemo@fake-remote\x1b[0m:\x1b[1;34m~\x1b[0m$ ";

impl FakeRemote {
    /// A new session: the banner and the first prompt.
    pub fn connect() -> FakeRemote {
        let mut r = FakeRemote { line: String::new(), out: Vec::new(), size: (80, 24), escape: 0, closed: false };
        r.say("Connected to a fake remote shell (no network). Type \x1b[1mhelp\x1b[0m.\r\n");
        r.say(PROMPT);
        r
    }

    fn say(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// The terminal has a new size.
    pub fn window_change(&mut self, cols: u32, rows: u32) {
        self.size = (cols, rows);
    }

    /// What the remote side sends back, since the last call.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    /// Bytes from the terminal: keys, pastes, answers to queries.
    pub fn receive(&mut self, bytes: &[u8]) {
        if self.closed {
            return;
        }
        for c in String::from_utf8_lossy(bytes).chars() {
            match (self.escape, c) {
                // ESC [ ... final: an arrow or another key; nothing to do here
                (1, '[') | (1, 'O') => self.escape = 2,
                (1, _) => self.escape = 0,
                (2, c) if ('@'..='~').contains(&c) => self.escape = 0,
                (2, _) => {}
                (_, '\x1b') => self.escape = 1,
                (_, '\r') => {
                    self.say("\r\n");
                    let line = std::mem::take(&mut self.line);
                    self.run(line.trim());
                    if !self.closed {
                        self.say(PROMPT);
                    }
                }
                (_, '\x7f' | '\x08') => {
                    if self.line.pop().is_some() {
                        self.say("\x08 \x08");
                    }
                }
                (_, '\x03') => {
                    self.line.clear();
                    self.say("^C\r\n");
                    self.say(PROMPT);
                }
                (_, '\x15') => {
                    let n = self.line.chars().count();
                    self.line.clear();
                    self.say(&"\x08 \x08".repeat(n));
                }
                (_, c) if !c.is_control() => {
                    self.line.push(c);
                    let mut b = [0; 4];
                    self.out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, line: &str) {
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        match cmd {
            "" => {}
            "help" => self.say("commands: help, echo TEXT, size, colors, whoami, uname, clear, exit\r\n"),
            "echo" => self.say(&format!("{rest}\r\n")),
            "size" => self.say(&format!("{} columns, {} rows\r\n", self.size.0, self.size.1)),
            "whoami" => self.say("demo\r\n"),
            "uname" => self.say("FakeOS fake-remote 1.0\r\n"),
            "colors" => {
                let mut s = String::new();
                for i in 0..16 {
                    let code = if i < 8 { 40 + i } else { 100 + i - 8 };
                    s += &format!("\x1b[{code}m {i:>2} ");
                }
                self.say(&(s + "\x1b[0m\r\n"));
            }
            "clear" => self.say("\x1b[2J\x1b[H"),
            "exit" => {
                self.say("logout\r\n");
                self.closed = true;
            }
            other => self.say(&format!("{other}: command not found\r\n")),
        }
    }
}
