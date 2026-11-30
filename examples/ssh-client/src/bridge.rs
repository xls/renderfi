//! The wiring between the terminal widget and the SSH session. Nothing in
//! this file knows SSH: the session is a pair of queues ([`Command`] to
//! it, [`Event`] from it), so the tests drive the wiring with a fake
//! channel and no server.

use renderfi::{Action, NodeId, Ui};
use rf_terminal::actions;
use std::path::PathBuf;

/// How the user proves who they are.
#[derive(Clone, Debug, PartialEq)]
pub enum Auth {
    Password(String),
    /// A private key file (OpenSSH format), with its passphrase when it has one.
    KeyFile { path: PathBuf, passphrase: Option<String> },
}

/// Where to connect: `user@host:port`.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl Target {
    /// `user@host`, `user@host:2222` or `host` (then the user is `default_user`).
    pub fn parse(s: &str, default_user: &str) -> Result<Target, String> {
        let s = s.trim();
        let (user, rest) = match s.rsplit_once('@') {
            Some((u, r)) => (u.to_string(), r),
            None => (default_user.to_string(), s),
        };
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, p.parse::<u16>().map_err(|_| format!("'{p}' is not a port number"))?),
            _ => (rest, 22),
        };
        if host.is_empty() {
            return Err("give a host: user@host or user@host:port".into());
        }
        if user.is_empty() {
            return Err("give a user name: user@host".into());
        }
        Ok(Target { user, host: host.to_string(), port })
    }
}

/// The size of the terminal: cells and device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub cols: u32,
    pub rows: u32,
    pub width_px: u32,
    pub height_px: u32,
}

/// What the UI asks of the session.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Connect { target: Target, auth: Auth, size: Size },
    /// Bytes for the remote shell (keys, pastes, answers of the terminal).
    Input(Vec<u8>),
    /// The terminal has a new size: SSH's window-change.
    Resize(Size),
    /// The user's answer about an unknown host key: trust it (it is added
    /// to known_hosts) or not.
    TrustHostKey(bool),
    Disconnect,
}

/// What the session tells the UI.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A step of the connection, for the status line.
    Status(String),
    /// The host's key is not in known_hosts: ask the user (answer with
    /// [`Command::TrustHostKey`]).
    UnknownHostKey { host: String, fingerprint: String },
    /// The shell is open.
    Connected,
    /// Bytes from the remote shell.
    Output(Vec<u8>),
    /// The connection ended: why (empty: the shell exited).
    Closed(String),
}

/// The state of the connection, as the UI shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Connecting,
    /// Waiting for the user's answer about the host key.
    AskingHostKey { host: String, fingerprint: String },
    Connected,
    /// Closed, with the reason (shown as an error when not empty).
    Closed(String),
}

/// The terminal and the session, joined.
pub struct Bridge {
    pub term: NodeId,
    send: Box<dyn Fn(Command) + Send>,
    /// The terminal's size, from its term.resize actions.
    pub size: Size,
    pub state: State,
    /// The last status text.
    pub status: String,
}

impl Bridge {
    pub fn new(term: NodeId, send: impl Fn(Command) + Send + 'static) -> Bridge {
        Bridge { term, send: Box::new(send), size: Size { cols: 80, rows: 24, ..Size::default() }, state: State::Idle, status: String::new() }
    }

    pub fn connect(&mut self, target: Target, auth: Auth) {
        self.status = format!("connecting to {}:{} as {}", target.host, target.port, target.user);
        self.state = State::Connecting;
        (self.send)(Command::Connect { target, auth, size: self.size });
    }

    pub fn disconnect(&mut self) {
        (self.send)(Command::Disconnect);
    }

    pub fn trust_host_key(&mut self, yes: bool) {
        if matches!(self.state, State::AskingHostKey { .. }) {
            self.state = State::Connecting;
            (self.send)(Command::TrustHostKey(yes));
        }
    }

    /// The terminal's actions: its bytes and its size go to the session.
    pub fn actions(&mut self, actions: &[Action]) {
        for a in actions.iter().filter(|a| a.node == self.term && a.event == "emit") {
            let text = a.payload.as_str().unwrap_or_default();
            match &*a.name {
                actions::INPUT if self.state == State::Connected => (self.send)(Command::Input(text.as_bytes().to_vec())),
                actions::RESIZE => {
                    let n: Vec<u32> = text.split(' ').filter_map(|v| v.parse().ok()).collect();
                    if let [cols, rows, width_px, height_px] = n[..] {
                        self.size = Size { cols, rows, width_px, height_px };
                        if self.state == State::Connected {
                            (self.send)(Command::Resize(self.size));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// An event of the session: output goes into the terminal.
    pub fn event(&mut self, ui: &mut Ui, event: Event) {
        match event {
            Event::Status(s) => self.status = s,
            Event::UnknownHostKey { host, fingerprint } => self.state = State::AskingHostKey { host, fingerprint },
            Event::Connected => {
                self.state = State::Connected;
                self.status = "connected".into();
                // the terminal may have changed its size while we connected
                (self.send)(Command::Resize(self.size));
            }
            Event::Output(bytes) => {
                rf_terminal::write(ui, self.term, &bytes);
            }
            Event::Closed(why) => {
                self.status = if why.is_empty() { "the remote shell ended".into() } else { why.clone() };
                self.state = State::Closed(why);
                rf_terminal::write(ui, self.term, b"\r\n\x1b[2m[connection closed]\x1b[0m\r\n");
            }
        }
    }
}
