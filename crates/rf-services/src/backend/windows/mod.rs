//! Windows: shell dialogs over COM, `ShellExecuteW`, tray balloons,
//! a named mutex and pipe for single instance, and the registry for URL
//! schemes. All declarations are by hand in `ffi.rs`.
//!
//! - Dialogs: `IFileOpenDialog` / `IFileSaveDialog`, each on its own
//!   worker thread in a single-threaded COM apartment. `Show` blocks that
//!   thread only; the owner window stays disabled while the dialog is up,
//!   as with any modal dialog, but the UI thread keeps running.
//! - Opening: `ShellExecuteW(open)` on a short worker thread (it may load
//!   shell extensions and take a while).
//! - Notifications: see `notify.rs`.

#[cfg(feature = "credentials")]
pub(crate) mod credman;
mod dialog;
mod ffi;
pub(crate) mod instance;
mod notify;
pub(crate) mod register;

use super::{Backend, DialogKind};
use crate::{Event, FileDialog, Handle, Notification, Options, RequestId};

pub(crate) struct Windows {
    handle: Handle,
    app_name: String,
    /// The tray icon thread, started by the first notification.
    tray: Option<notify::Tray>,
}

impl Windows {
    pub(crate) fn new(options: &Options, handle: Handle) -> Windows {
        Windows { handle, app_name: options.app_name.clone(), tray: None }
    }
}

/// Runs `work` on a new thread; tells `handle` when no thread can start.
fn spawn(handle: &Handle, id: RequestId, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name("rf-services".into()).spawn(work) {
        handle.failed(id, format!("cannot start a thread: {e}"));
    }
}

impl Backend for Windows {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        let (d, handle) = (d.clone(), self.handle.clone());
        spawn(&self.handle, id, move || match dialog::show(kind, &d) {
            Ok(paths) => handle.send(Event::Files { request: id, paths }),
            Err(e) => handle.failed(id, e),
        });
    }

    fn notify(&mut self, id: RequestId, n: &Notification) {
        let (name, handle) = (&self.app_name, &self.handle);
        self.tray.get_or_insert_with(|| notify::Tray::start(name, handle.clone())).notify(id, n);
    }

    fn close_notification(&mut self, id: RequestId) {
        if let Some(t) = &self.tray {
            t.close(id);
        }
    }

    fn open(&mut self, id: RequestId, url: &str) {
        // a file URL opens as a path, which every handler understands
        let target = crate::path_from_file_url(url).map(|p| p.into_os_string()).unwrap_or_else(|| url.into());
        let handle = self.handle.clone();
        spawn(&self.handle, id, move || {
            let _com = ffi::Apartment::enter();
            let (op, target) = (ffi::wide("open"), ffi::wide(&target));
            // SAFETY: zero-terminated strings that live across the call.
            let r = unsafe { ffi::ShellExecuteW(0, op.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), ffi::SW_SHOWNORMAL) };
            if r > 32 {
                handle.send(Event::Opened { request: id });
            } else {
                handle.failed(id, format!("ShellExecute failed ({r})"));
            }
        });
    }
}
