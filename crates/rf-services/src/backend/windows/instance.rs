//! Single instance on Windows: a named mutex and a named pipe.
//!
//! The first instance creates the mutex `Local\rf-<app_id>` (one per
//! logon session) and serves the pipe `\\.\pipe\rf-<app_id>-<user>`. A
//! later launch finds the mutex already there, writes its launch into the
//! pipe and exits. The pipe refuses remote clients, and its default
//! security lets only the same user (and administrators) write to it.
//!
//! This code is native only (Windows), so it may use the standard clock.
#![allow(clippy::disallowed_methods)]

use super::ffi::*;
use crate::instance::{self, Launch, Listener, TIMEOUT};
use crate::{Error, Handle, Options};
use std::fs::{File, OpenOptions};
use std::os::windows::io::FromRawHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn last_error(what: &str) -> Error {
    Error(format!("{what}: {}", std::io::Error::last_os_error()))
}

pub(crate) fn claim(options: &Options, launch: &Launch, handle: Handle) -> Result<Option<Listener>, Error> {
    let name = instance::file_name(&options.app_id);
    let user = instance::file_name(&std::env::var("USERNAME").unwrap_or_default());
    let pipe = format!(r"\\.\pipe\rf-{name}-{user}");
    // SAFETY: a zero-terminated name; the handle is closed below or by the listener.
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide(format!(r"Local\rf-{name}")).as_ptr()) };
    if mutex == 0 {
        return Err(last_error("CreateMutex"));
    }
    // SAFETY: right after the call that set it
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: our handle
        unsafe { CloseHandle(mutex) };
        forward(&pipe, launch)?;
        return Ok(None);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (stopped, schemes, path) = (stop.clone(), options.url_schemes.clone(), pipe.clone());
    let serve = move || {
        let wpath = wide(&path);
        while !stopped.load(Ordering::Acquire) {
            // SAFETY: valid arguments; the handle goes into a File that closes it.
            let h = unsafe { CreateNamedPipeW(wpath.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, std::ptr::null()) };
            if h == INVALID_HANDLE_VALUE {
                return;
            }
            // SAFETY: a pipe handle we own; blocks until a client connects.
            let connected = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            // SAFETY: we own the handle; the File closes it.
            let file = unsafe { File::from_raw_handle(h as _) };
            if connected && !stopped.load(Ordering::Acquire) {
                instance::serve(&file, &schemes, &handle);
            }
        }
    };
    std::thread::Builder::new().name("rf-services-instance".into()).spawn(serve)?;
    let mutex = mutex as usize;
    Ok(Some(Listener {
        stop: Box::new(move || {
            stop.store(true, Ordering::Release);
            // wake the thread waiting for a client
            if let Ok(f) = OpenOptions::new().read(true).write(true).open(&pipe) {
                instance::send_stop(f);
            }
            // SAFETY: our handle; closing it ends our claim
            unsafe { CloseHandle(mutex as HANDLE) };
        }),
    }))
}

/// Sends the launch to the first instance. Its pipe may be busy (another
/// launch at the same time) or not made yet, so try for a while.
fn forward(pipe: &str, launch: &Launch) -> Result<(), Error> {
    let end = Instant::now() + TIMEOUT;
    loop {
        match OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(f) => return Ok(instance::send(f, launch)?),
            Err(e) if Instant::now() >= end => return Err(Error(format!("the running instance does not answer: {e}"))),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
