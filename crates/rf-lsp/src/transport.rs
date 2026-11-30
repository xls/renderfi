//! A server process and its pipes. Three worker threads do the slow work,
//! so the UI thread never waits on a pipe or parses a message:
//!
//! - the writer turns JSON values into framed messages on the server's
//!   stdin (one big `didOpen` is written while the UI goes on);
//! - the reader reads framed messages from stdout and parses them;
//! - a third reads stderr (servers log there).
//!
//! What the reader gets goes into a channel, and the wake callback runs,
//! the same way asset files arrive (`Ui::set_wake_callback`).

use crate::framing::{read_message, write_message};
use rf_util::Json;
use std::io::{BufRead, BufReader, BufWriter};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

/// The callback that wakes the app's event loop.
pub(crate) type Wake = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

pub(crate) fn wake(w: &Wake) {
    if let Some(f) = w.lock().ok().and_then(|f| f.clone()) {
        f();
    }
}

/// What came from a server.
#[derive(Debug)]
pub(crate) enum Incoming {
    Message(Json),
    /// A line the server wrote to stderr.
    Stderr(String),
    /// The server's stdout closed: it ended (the text says how).
    Closed(String),
}

/// Messages from all servers: (server key, start number, what came).
pub(crate) type Inbox = Sender<(u32, u32, Incoming)>;
pub(crate) type InboxReader = Receiver<(u32, u32, Incoming)>;

/// A running server process.
pub(crate) struct Transport {
    out: Sender<Json>,
    child: Arc<Mutex<Child>>,
}

/// How a program is started.
pub(crate) struct Spawn<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: &'a [(String, String)],
}

impl Transport {
    /// Start the program and its threads. Messages it sends go to `inbox`
    /// tagged with `key` and `generation`.
    pub fn spawn(s: &Spawn, key: u32, generation: u32, inbox: Inbox, wake_cb: Wake) -> std::io::Result<Transport> {
        let mut cmd = Command::new(s.program);
        cmd.args(s.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(dir) = s.cwd {
            cmd.current_dir(dir);
        }
        for (k, v) in s.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            // no console window for the server
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let child = Arc::new(Mutex::new(child));
        let (out, rx) = channel::<Json>();
        let name = s.program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

        std::thread::Builder::new().name(format!("lsp-write {name}")).spawn(move || {
            let mut w = BufWriter::new(stdin);
            let mut body = String::new();
            for msg in rx {
                body.clear();
                use std::fmt::Write;
                let _ = write!(body, "{msg}");
                if write_message(&mut w, &body).is_err() {
                    break;
                }
            }
            // the channel closed: dropping stdin tells the server to end
        })?;

        let (inbox2, wake2, child2) = (inbox.clone(), wake_cb.clone(), child.clone());
        std::thread::Builder::new().name(format!("lsp-read {name}")).spawn(move || {
            let mut r = BufReader::with_capacity(1 << 16, stdout);
            let why = loop {
                match read_message(&mut r) {
                    Ok(Some(body)) => {
                        let msg = match std::str::from_utf8(&body).map_err(|e| e.to_string()).and_then(Json::parse) {
                            Ok(m) => Incoming::Message(m),
                            Err(e) => Incoming::Stderr(format!("a message that is not JSON: {e}")),
                        };
                        if inbox2.send((key, generation, msg)).is_err() {
                            return;
                        }
                        wake(&wake2);
                    }
                    Ok(None) => break "the server closed its output".to_string(),
                    Err(e) => break format!("reading from the server: {e}"),
                }
            };
            let status = wait_for(&child2, Duration::from_millis(500));
            let _ = inbox2.send((key, generation, Incoming::Closed(format!("{why} ({status})"))));
            wake(&wake2);
        })?;

        std::thread::Builder::new().name(format!("lsp-stderr {name}")).spawn(move || {
            let mut r = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if inbox.send((key, generation, Incoming::Stderr(line.trim_end().to_string()))).is_err() {
                            break;
                        }
                    }
                }
            }
        })?;
        Ok(Transport { out, child })
    }

    /// Send a message (it is written on the writer thread).
    pub fn send(&self, msg: Json) {
        let _ = self.out.send(msg);
    }

    /// End the process now.
    pub fn kill(&self) {
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

impl Drop for Transport {
    /// The writer ends and closes stdin, which tells a server to exit. One
    /// that is still there after two seconds is killed (on a thread, so
    /// nothing waits).
    fn drop(&mut self) {
        let child = self.child.clone();
        let _ = std::thread::Builder::new().name("lsp-reap".into()).spawn(move || {
            if wait_for(&child, Duration::from_secs(2)) == "still running"
                && let Ok(mut c) = child.lock()
            {
                let _ = c.kill();
                let _ = c.wait();
            }
        });
    }
}

/// Wait up to `limit` for the process to end; says how it ended.
fn wait_for(child: &Mutex<Child>, limit: Duration) -> String {
    let until = Instant::now() + limit;
    loop {
        match child.lock().map(|mut c| c.try_wait()) {
            Ok(Ok(Some(status))) => return status.to_string(),
            Ok(Ok(None)) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            Ok(Ok(None)) => return "still running".into(),
            _ => return "unknown".into(),
        }
    }
}
