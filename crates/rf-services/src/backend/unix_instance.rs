//! Single instance on unix: a lock file and a unix socket.
//!
//! In the runtime folder (`$XDG_RUNTIME_DIR`, which only the user can
//! read) live `<app_id>.lock` and `<app_id>.socket`. The first instance
//! holds an exclusive `flock` on the lock file for its whole life and
//! listens on the socket. A later launch cannot take the lock, so it
//! connects to the socket, sends its launch and exits. The lock makes this
//! free of races: a socket left by a crashed instance is simply replaced,
//! because the kernel drops the lock of a dead process.
//!
//! This works in sandboxes too (a Flatpak gets its own runtime folder).
//!
//! This code is native only (unix), so it may use the standard clock.
#![allow(clippy::disallowed_methods)]

use crate::instance::{self, Launch, Listener, TIMEOUT};
use crate::{Error, Handle, Options};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
    fn getuid() -> u32;
}

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

/// The folder for the lock and the socket.
fn runtime_dir(options: &Options) -> std::io::Result<PathBuf> {
    if let Some(d) = &options.runtime_dir {
        return Ok(d.clone());
    }
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    // a folder only we can use (the temp folder is shared on Linux)
    // SAFETY: getuid has no arguments and cannot fail.
    let dir = std::env::temp_dir().join(format!("rf-{}", unsafe { getuid() }));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            use std::os::unix::fs::MetadataExt;
            let m = std::fs::symlink_metadata(&dir)?;
            // SAFETY: as above
            if !m.is_dir() || m.uid() != unsafe { getuid() } || m.mode() & 0o077 != 0 {
                return Err(std::io::Error::other(format!("{} is not a private folder", dir.display())));
            }
            Ok(dir)
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn claim(options: &Options, launch: &Launch, handle: Handle) -> Result<Option<Listener>, Error> {
    let dir = runtime_dir(options)?;
    let name = instance::file_name(&options.app_id);
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(dir.join(format!("{name}.lock")))?;
    let socket = dir.join(format!("{name}.socket"));
    if !take_lock_or_forward(&lock, &socket, launch)? {
        return Ok(None);
    }
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let stop = Arc::new(AtomicBool::new(false));
    let schemes = options.url_schemes.clone();
    let stopped = stop.clone();
    std::thread::Builder::new().name("rf-services-instance".into()).spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::Acquire) {
                return;
            }
            let Ok(stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(TIMEOUT));
            let _ = stream.set_write_timeout(Some(TIMEOUT));
            instance::serve(stream, &schemes, &handle);
        }
    })?;
    Ok(Some(Listener { stop: Box::new(move || stop_listening(&stop, &socket, &lock)) }))
}

/// Ends the listener thread (it wakes for one more connection), removes
/// the socket and lets the lock go.
fn stop_listening(stop: &AtomicBool, socket: &Path, _lock: &File) {
    stop.store(true, Ordering::Release);
    if let Ok(s) = UnixStream::connect(socket) {
        instance::send_stop(s);
    }
    let _ = std::fs::remove_file(socket);
}

/// True when we got the lock (we are the first instance). Else sends our
/// launch to the instance that holds it. That instance may still be
/// starting (no socket yet) or be ending (it lets the lock go soon), so
/// both are tried again for a while.
fn take_lock_or_forward(lock: &File, socket: &Path, launch: &Launch) -> Result<bool, Error> {
    let end = Instant::now() + TIMEOUT;
    loop {
        // SAFETY: a valid descriptor that `lock` owns.
        if unsafe { flock(lock.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
            return Ok(true);
        }
        match UnixStream::connect(socket) {
            Ok(s) => {
                s.set_read_timeout(Some(TIMEOUT))?;
                s.set_write_timeout(Some(TIMEOUT))?;
                instance::send(s, launch)?;
                return Ok(false);
            }
            Err(e) if Instant::now() >= end => return Err(Error(format!("the running instance does not answer: {e}"))),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
