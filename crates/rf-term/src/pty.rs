//! Pseudo terminals: run a program (the shell) with a pty as its terminal.
//!
//! The public API is the same on every OS. The OS code is in one module
//! below: Linux and macOS use libc functions declared by hand, no crates
//! (the two differ only in a few numbers); Windows uses ConPTY (Windows 10
//! 1809 and later). On other systems [`Pty::spawn`] returns `Unsupported`.

use std::fs::File;
use std::io;

/// A program running on a pseudo terminal. Read its output from
/// [`Pty::reader`] (blocking; use a thread), write input with
/// [`Pty::write`]. Dropping it hangs up the terminal.
pub struct Pty {
    /// The program's output.
    output: File,
    /// The program's input. On Unix the same pty as `output`.
    input: File,
    child: sys::Child,
    /// [`Pty::try_wait`] saw the exit: the process is gone (its id may be
    /// used again), so no signal goes to it any more.
    reaped: std::sync::atomic::AtomicBool,
}

/// What to run.
#[derive(Clone, Debug, Default)]
pub struct Command {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    /// Arguments after the program name.
    pub args: Vec<String>,
    /// `argv[0]`; the program name when empty. A leading '-' makes a shell a login shell.
    pub arg0: String,
    /// Variables added to (or replacing) the inherited environment.
    pub env: Vec<(String, String)>,
    /// Working directory; the current one when empty.
    pub dir: String,
}

impl Command {
    /// The user's shell (`$SHELL`, else `/bin/sh`) with the variables of
    /// [`crate::terminfo::env`]: `TERM=rf-term` when its terminfo entry is
    /// installed (else `xterm-256color`), `COLORTERM=truecolor`, and
    /// `TERM_PROGRAM=app`, `TERM_PROGRAM_VERSION=version`. On macOS it is a
    /// login shell, like in Terminal.app: apps started from the Finder have
    /// a bare environment, and the login files set `PATH`.
    ///
    /// On Windows: `$SHELL` when it names a program found there, else
    /// PowerShell 7 (`pwsh.exe`), else Windows PowerShell, else `%COMSPEC%`
    /// (`cmd.exe`).
    pub fn shell(app: &str, version: &str) -> Command {
        if cfg!(windows) {
            let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty() && find_program(s).is_some_and(|p| p.is_file()));
            let program = shell
                .or_else(|| ["pwsh.exe", "powershell.exe"].into_iter().find(|p| find_program(p).is_some()).map(String::from))
                .or_else(|| std::env::var("COMSPEC").ok())
                .unwrap_or_else(|| "cmd.exe".into());
            return Command { program, env: crate::terminfo::env(app, version), ..Default::default() };
        }
        let program = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        let arg0 = if cfg!(target_os = "macos") { format!("-{}", program.rsplit('/').next().unwrap_or(&program)) } else { String::new() };
        Command { program, arg0, env: crate::terminfo::env(app, version), ..Default::default() }
    }
}

/// Sends bytes to the program from a thread of its own; see [`Pty::writer`].
#[derive(Clone)]
pub struct Writer {
    tx: std::sync::mpsc::Sender<Vec<u8>>,
}

impl Writer {
    /// Queue bytes for the program (returns at once).
    pub fn send(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.tx.send(bytes.to_vec());
        }
    }
}

/// Window size: cells and pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub width_px: u16,
    pub height_px: u16,
}

impl Pty {
    /// Start `cmd` on a new pty of `size`.
    pub fn spawn(cmd: &Command, size: Size) -> io::Result<Pty> {
        let (output, input, child) = sys::spawn(cmd, size)?;
        Ok(Pty { output, input, child, reaped: std::sync::atomic::AtomicBool::new(false) })
    }

    /// A second handle to read the program's output from (blocking reads;
    /// a read error or 0 bytes means the program exited).
    pub fn reader(&self) -> io::Result<File> {
        self.output.try_clone()
    }

    /// A writer on its own thread: [`Writer::send`] never blocks, so a big
    /// paste does not stall the caller (the UI) while the program reads
    /// it slowly. Bytes arrive in the order sent.
    pub fn writer(&self) -> io::Result<Writer> {
        let mut file = self.input.try_clone()?;
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new().name("pty writer".into()).spawn(move || {
            use io::Write as _;
            for bytes in rx {
                if file.write_all(&bytes).is_err() {
                    return;
                }
            }
        })?;
        Ok(Writer { tx })
    }

    /// Send bytes to the program (keys, paste). Blocks while the program
    /// does not read.
    pub fn write(&self, bytes: &[u8]) -> io::Result<()> {
        use io::Write as _;
        (&self.input).write_all(bytes)
    }

    /// Tell the program the new window size (it gets SIGWINCH; on Windows
    /// the console is resized).
    pub fn resize(&self, size: Size) -> io::Result<()> {
        sys::set_size(&self.child, size)
    }

    /// The child's process id.
    pub fn pid(&self) -> i32 {
        self.child.pid()
    }

    /// The exit status if the program has ended (does not block). Once it
    /// gave the status, the process is gone: later calls give `None`.
    pub fn try_wait(&self) -> Option<i32> {
        use std::sync::atomic::Ordering;
        if self.reaped.load(Ordering::Acquire) {
            return None;
        }
        let status = sys::try_wait(&self.child);
        if status.is_some() {
            self.reaped.store(true, Ordering::Release);
        }
        status
    }

    /// Hang up the terminal: the program gets SIGHUP (on Windows the
    /// console closes). Nothing when it has ended already.
    pub fn hang_up(&self) {
        if !self.reaped.load(std::sync::atomic::Ordering::Acquire) {
            sys::hang_up(&self.child);
        }
    }

    /// Hang up and wait on a thread of its own until the program has
    /// ended (at most `limit`), so it does not stay behind as a zombie.
    /// For a terminal that goes away while its program still runs.
    pub fn close(self, limit: std::time::Duration) {
        let run = move || {
            self.hang_up();
            let start = rf_util::time::Instant::now();
            while self.try_wait().is_none() && !self.reaped.load(std::sync::atomic::Ordering::Acquire) && start.elapsed() < limit {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        if std::thread::Builder::new().name("pty close".into()).spawn(run).is_err() {
            // no threads (the web has no pty anyway): the drop hangs up
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.hang_up();
    }
}

#[cfg_attr(not(any(target_os = "linux", target_os = "macos", windows)), allow(unused_imports))]
use rf_util::paths::find_program;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sys {
    //! Linux and macOS: posix_openpt + fork/execve. The calls are the same
    //! on both; the flag and ioctl numbers are in `os`.

    use super::{Command, Size, find_program};
    use os::*;
    use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd};

    /// The numbers of the common Linux ABI (x86, x86_64, arm, aarch64, riscv).
    #[cfg(target_os = "linux")]
    mod os {
        use std::ffi::{c_int, c_ulong};
        pub const O_NOCTTY: c_int = 0o400;
        pub const O_CLOEXEC: c_int = 0o2000000;
        /// Linux takes O_CLOEXEC in posix_openpt.
        pub const OPENPT_FLAGS: c_int = O_RDWR | O_NOCTTY | O_CLOEXEC;
        pub const TIOCSCTTY: c_ulong = 0x540E;
        pub const TIOCSWINSZ: c_ulong = 0x5414;
        pub const O_RDWR: c_int = 0o2;
    }

    /// The numbers of macOS (`<sys/fcntl.h>`, `<sys/ttycom.h>`; the same on
    /// arm64 and x86_64).
    #[cfg(target_os = "macos")]
    mod os {
        use std::ffi::{c_int, c_ulong};
        pub const O_RDWR: c_int = 0x2;
        pub const O_NOCTTY: c_int = 0x20000;
        pub const O_CLOEXEC: c_int = 0x1000000;
        /// macOS only allows O_RDWR and O_NOCTTY in posix_openpt; the
        /// close-on-exec flag is set with fcntl after.
        pub const OPENPT_FLAGS: c_int = O_RDWR | O_NOCTTY;
        /// `_IO('t', 97)`.
        pub const TIOCSCTTY: c_ulong = 0x2000_7461;
        /// `_IOW('t', 103, struct winsize)`.
        pub const TIOCSWINSZ: c_ulong = 0x8008_7467;
    }

    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;
    const SIGHUP: c_int = 1;
    const SIGPIPE: c_int = 13;
    const SIG_DFL: usize = 0;
    const WNOHANG: c_int = 1;

    #[repr(C)]
    struct Winsize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }

    unsafe extern "C" {
        fn posix_openpt(flags: c_int) -> c_int;
        fn grantpt(fd: c_int) -> c_int;
        fn unlockpt(fd: c_int) -> c_int;
        fn ptsname_r(fd: c_int, buf: *mut c_char, len: usize) -> c_int;
        fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn fork() -> c_int;
        fn setsid() -> c_int;
        fn dup2(old: c_int, new: c_int) -> c_int;
        fn chdir(path: *const c_char) -> c_int;
        fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int;
        fn signal(sig: c_int, handler: usize) -> usize;
        fn kill(pid: c_int, sig: c_int) -> c_int;
        fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
        fn _exit(code: c_int) -> !;
    }

    fn check(r: c_int) -> io::Result<c_int> {
        if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) }
    }

    fn cstr(s: impl Into<Vec<u8>>) -> io::Result<CString> {
        CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in a command string"))
    }

    /// The child and the pty's master side (for the size).
    pub struct Child {
        pid: i32,
        master: File,
    }

    impl Child {
        pub fn pid(&self) -> i32 {
            self.pid
        }
    }

    pub fn set_size(child: &Child, size: Size) -> io::Result<()> {
        set_master_size(&child.master, size)
    }

    fn set_master_size(master: &File, size: Size) -> io::Result<()> {
        set_fd_size(master.as_raw_fd(), size)
    }

    fn set_fd_size(fd: c_int, size: Size) -> io::Result<()> {
        let ws = Winsize { ws_row: size.rows, ws_col: size.cols, ws_xpixel: size.width_px, ws_ypixel: size.height_px };
        // SAFETY: the fd is open; TIOCSWINSZ reads one Winsize.
        check(unsafe { ioctl(fd, TIOCSWINSZ, &ws as *const Winsize as *const c_void) })?;
        Ok(())
    }

    /// The output and input handles (both the pty) and the child.
    pub fn spawn(cmd: &Command, size: Size) -> io::Result<(File, File, Child)> {
        // everything the child needs is made before fork: after fork only
        // async-signal-safe calls are allowed
        let path = find_program(&cmd.program).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{} not found", cmd.program)))?;
        let path = cstr(path.into_os_string().into_encoded_bytes())?;
        let arg0 = if cmd.arg0.is_empty() { cmd.program.rsplit('/').next().unwrap_or(&cmd.program).to_string() } else { cmd.arg0.clone() };
        let args: Vec<CString> = std::iter::once(arg0).chain(cmd.args.iter().cloned()).map(cstr).collect::<io::Result<_>>()?;
        let mut argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        argv.push(std::ptr::null());
        let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| !cmd.env.iter().any(|(n, _)| n == k)).collect();
        env.extend(cmd.env.iter().cloned());
        let env: Vec<CString> = env.into_iter().map(|(k, v)| cstr(format!("{k}={v}"))).collect::<io::Result<_>>()?;
        let mut envp: Vec<*const c_char> = env.iter().map(|e| e.as_ptr()).collect();
        envp.push(std::ptr::null());
        let dir = if cmd.dir.is_empty() { None } else { Some(cstr(cmd.dir.as_str())?) };

        // SAFETY: plain libc calls on fds we own; buffers are large enough.
        unsafe {
            let fd = check(posix_openpt(OPENPT_FLAGS))?;
            let master = File::from_raw_fd(fd);
            if OPENPT_FLAGS & O_CLOEXEC == 0 {
                check(fcntl(fd, F_SETFD, FD_CLOEXEC))?;
            }
            check(grantpt(fd))?;
            check(unlockpt(fd))?;
            let mut name = [0 as c_char; 128];
            let r = ptsname_r(fd, name.as_mut_ptr(), name.len());
            if r != 0 {
                // Linux returns the error number, macOS -1 with errno set
                return Err(if r > 0 { io::Error::from_raw_os_error(r) } else { io::Error::last_os_error() });
            }
            let slave = check(open(name.as_ptr(), O_RDWR | O_NOCTTY | O_CLOEXEC))?;
            // the size goes on the slave: macOS refuses TIOCSWINSZ on the
            // master until the slave is open (ENOTTY); Linux takes either
            if let Err(e) = set_fd_size(slave, size) {
                close(slave);
                return Err(e);
            }
            let pid = fork();
            if pid < 0 {
                let e = io::Error::last_os_error();
                close(slave);
                return Err(e);
            }
            if pid == 0 {
                // the child: a new session with the pty as its terminal
                setsid();
                ioctl(slave, TIOCSCTTY, 0 as c_int);
                dup2(slave, 0);
                dup2(slave, 1);
                dup2(slave, 2);
                if slave > 2 {
                    close(slave);
                }
                if let Some(d) = &dir {
                    chdir(d.as_ptr());
                }
                // Rust ignores SIGPIPE; ignored signals survive exec
                signal(SIGPIPE, SIG_DFL);
                execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr());
                _exit(127);
            }
            close(slave);
            Ok((master.try_clone()?, master.try_clone()?, Child { pid, master }))
        }
    }

    pub fn try_wait(child: &Child) -> Option<i32> {
        let mut status = 0;
        // SAFETY: waitpid on our own child.
        let r = unsafe { waitpid(child.pid, &mut status, WNOHANG) };
        (r == child.pid).then_some(status)
    }

    pub fn hang_up(child: &Child) {
        let pid = child.pid;
        // SAFETY: signals to our own child; reap it if it already ended.
        unsafe {
            kill(pid, SIGHUP);
            let mut status = 0;
            waitpid(pid, &mut status, WNOHANG);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod sys {
    use super::{Command, Size};
    use std::fs::File;
    use std::io;

    pub struct Child;

    impl Child {
        pub fn pid(&self) -> i32 {
            0
        }
    }

    fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "no pty support on this OS yet")
    }
    pub fn spawn(_cmd: &Command, _size: Size) -> io::Result<(File, File, Child)> {
        Err(unsupported())
    }
    pub fn set_size(_child: &Child, _size: Size) -> io::Result<()> {
        Err(unsupported())
    }
    pub fn try_wait(_child: &Child) -> Option<i32> {
        None
    }
    pub fn hang_up(_child: &Child) {}
}

#[cfg(windows)]
#[path = "pty_windows.rs"]
mod sys;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn runs_a_program_and_reads_its_output() {
        let cmd = Command { program: "sh".into(), args: vec!["-c".into(), "stty size; printf 'hi\\033[1m'".into()], ..Default::default() };
        let pty = Pty::spawn(&cmd, Size { cols: 77, rows: 22, ..Default::default() }).expect("spawn sh");
        let mut r = pty.reader().unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 256];
        // read until the program exits (EIO or 0 bytes)
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("22 77"), "{s:?}");
        assert!(s.contains("hi\x1b[1m"), "{s:?}");
    }

    #[test]
    fn a_big_paste_does_not_block_the_sender() {
        // the program reads nothing for a while: the pty buffer fills up
        let cmd = Command { program: "sh".into(), args: vec!["-c".into(), "sleep 1; head -c 4000000 >/dev/null; echo done".into()], ..Default::default() };
        let pty = Pty::spawn(&cmd, Size { cols: 80, rows: 24, ..Default::default() }).expect("spawn sh");
        let w = pty.writer().unwrap();
        let t = rf_util::time::Instant::now();
        // raw mode is not set: lines must be short for the tty's line buffer
        let line = [b"x".repeat(99), b"\n".to_vec()].concat();
        for _ in 0..40_000 {
            w.send(&line);
        }
        assert!(t.elapsed().as_millis() < 500, "sending took {:?}", t.elapsed());
        let mut r = pty.reader().unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            if out.windows(4).any(|w| w == b"done") {
                break;
            }
        }
        assert!(out.windows(4).any(|w| w == b"done"));
    }
}
