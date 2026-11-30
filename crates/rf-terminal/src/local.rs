//! Process mode: the program runs on a pseudo terminal (rf-term's pty).
//!
//! One thread reads the program's output into the terminal's inbox and
//! wakes the app's loop; rf-term's writer thread sends the input, so a
//! big paste never blocks the UI. The UI thread parses the output at the
//! next update.

use rf_term::pty::{Command, Pty, Size, Writer};
use std::collections::VecDeque;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What waits for the terminal on the UI thread: bytes for the screen,
/// from the reader thread or from the app ([`crate::write`]).
#[derive(Default)]
pub(crate) struct Inbox {
    pub queue: Mutex<VecDeque<Vec<u8>>>,
    /// The program's output ended (it exited or hung up).
    pub closed: AtomicBool,
}

impl Inbox {
    pub fn push(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(bytes);
        }
    }

    pub fn pop(&self) -> Option<Vec<u8>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }
}

/// What the reader thread calls after it put output into the inbox: it
/// marks the terminals of the UI as changed and wakes the app's loop.
pub(crate) type Notify = Arc<dyn Fn() + Send + Sync>;

/// A program on a pty.
pub(crate) struct Local {
    pty: Option<Pty>,
    writer: Writer,
    pub pid: i32,
    pub exit: Option<i32>,
}

impl Local {
    /// Start `cmd` and the reader thread.
    pub fn start(cmd: &Command, size: Size, inbox: Arc<Inbox>, notify: Notify) -> std::io::Result<Local> {
        let pty = Pty::spawn(cmd, size)?;
        let writer = pty.writer()?;
        let mut reader = pty.reader()?;
        let pid = pty.pid();
        std::thread::Builder::new().name("terminal reader".into()).spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        // wake the loop only when the inbox was empty: a flood wakes it once per frame
                        let was_empty = inbox.is_empty();
                        inbox.push(buf[..n].to_vec());
                        if was_empty {
                            notify();
                        }
                    }
                    _ => {
                        inbox.closed.store(true, Ordering::Release);
                        notify();
                        return;
                    }
                }
            }
        })?;
        Ok(Local { pty: Some(pty), writer, pid, exit: None })
    }

    pub fn send(&self, bytes: &[u8]) {
        self.writer.send(bytes);
    }

    pub fn resize(&self, size: Size) {
        if let Some(p) = &self.pty {
            let _ = p.resize(size);
        }
    }

    /// The exit status, once the program has ended.
    pub fn poll_exit(&mut self) -> Option<i32> {
        if self.exit.is_none() {
            self.exit = self.pty.as_ref().and_then(Pty::try_wait);
        }
        self.exit
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        // the terminal goes while the program may still run: hang up and
        // reap it on a thread, so no zombie stays
        if let Some(p) = self.pty.take() {
            p.close(std::time::Duration::from_secs(5));
        }
    }
}

/// The words of an attribute like `args="-c 'echo hi'"`: split at spaces,
/// with single and double quotes and backslashes as a POSIX shell reads
/// them (no variables, no globs).
pub(crate) fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut any) = (Vec::new(), String::new(), false);
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                any = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    cur.push(c);
                }
            }
            '"' => {
                any = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(n) = chars.next() {
                                if !matches!(n, '"' | '\\' | '$' | '`') {
                                    cur.push('\\');
                                }
                                cur.push(n);
                            }
                        }
                        c => cur.push(c),
                    }
                }
            }
            '\\' => {
                any = true;
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The command of a terminal's attributes. `command="$SHELL"` is the
/// user's shell (rf-term's `Command::shell`). Every program gets `TERM`,
/// `COLORTERM` and `TERM_PROGRAM` (rf-term's terminfo), then `env`.
pub(crate) fn command(program: &str, args: &str, cwd: &str, env: &str) -> Command {
    let version = env!("CARGO_PKG_VERSION");
    let mut cmd = if program.trim() == "$SHELL" {
        Command::shell("rf-terminal", version)
    } else {
        Command { program: program.trim().to_string(), env: rf_term::terminfo::env("rf-terminal", version), ..Default::default() }
    };
    cmd.args.extend(words(args));
    cmd.dir = cwd.to_string();
    for w in words(env) {
        if let Some((k, v)) = w.split_once('=')
            && !k.is_empty()
        {
            cmd.env.retain(|(name, _)| name != k);
            cmd.env.push((k.to_string(), v.to_string()));
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_split_like_a_shell() {
        assert_eq!(words("-c 'echo hi; ls'"), ["-c", "echo hi; ls"]);
        assert_eq!(words(r#"  a "b c" d\ e '' "#), ["a", "b c", "d e", ""]);
        assert_eq!(words(r#""say \"x\"" \$HOME"#), [r#"say "x""#, "$HOME"]);
        assert!(words("   ").is_empty());
        let cmd = command("sh", "-c 'printf hi'", "/tmp", "A=1 B='x y' TERM=dumb");
        assert_eq!((cmd.program.as_str(), cmd.args.as_slice(), cmd.dir.as_str()), ("sh", &["-c".to_string(), "printf hi".to_string()][..], "/tmp"));
        assert!(cmd.env.contains(&("B".into(), "x y".into())));
        // the app's variables win over the defaults
        assert_eq!(cmd.env.iter().filter(|(k, _)| k == "TERM").map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["dumb"]);
    }
}
