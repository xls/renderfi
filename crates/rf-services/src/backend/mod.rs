//! OS backends.
//!
//! Each OS is one module behind one `#[cfg]`. It gives:
//!
//! - `new(options, handle) -> Box<dyn Backend>`: dialogs, notifications
//!   and opening URLs. It is made the first time one of them is used. Its
//!   methods run on the UI thread and must return at once; answers go to
//!   `handle` (from the backend's own threads, or AppKit callbacks).
//! - `claim_instance(options, launch, handle)`: the single instance
//!   transport (shared by all unix systems).
//! - `register(registration, install)`: the URL scheme and file type
//!   install helper.
//!
//! A new OS is a new module and one line in each function here.

use crate::instance::{Launch, Listener};
use crate::{Error, FileDialog, Handle, Notification, Options, Registration, RequestId};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple; // macOS and iOS: notifications shared, dialogs and opening per OS
#[cfg(unix)]
mod unix_instance;
#[cfg(windows)]
mod windows;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogKind {
    Open,
    Save,
    Folder,
}

pub(crate) trait Backend: Send {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog);
    fn notify(&mut self, id: RequestId, n: &Notification);
    fn close_notification(&mut self, id: RequestId);
    /// `url`'s scheme was checked already.
    fn open(&mut self, id: RequestId, url: &str);
}

pub(crate) fn new(options: &Options, handle: Handle) -> Box<dyn Backend> {
    #[cfg(target_os = "linux")]
    return Box::new(linux::Linux::new(options, handle));
    #[cfg(windows)]
    return Box::new(windows::Windows::new(options, handle));
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    return Box::new(apple::Apple::new(options, handle));
    #[cfg(target_arch = "wasm32")]
    {
        let _ = options;
        Box::new(web::Web::new(handle))
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_arch = "wasm32")))]
    {
        let _ = options;
        Box::new(Unsupported(handle))
    }
}

/// None: another instance got the launch.
pub(crate) fn claim_instance(options: &Options, launch: &Launch, handle: Handle) -> Result<Option<Listener>, Error> {
    #[cfg(unix)]
    return unix_instance::claim(options, launch, handle);
    #[cfg(windows)]
    return windows::instance::claim(options, launch, handle);
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (options, launch, handle);
        Err(Error("single instance is not supported on this system".into()))
    }
}

/// `install` false: remove what an earlier install wrote.
pub(crate) fn register(r: &Registration, install: bool) -> Result<(), Error> {
    #[cfg(target_os = "linux")]
    return linux::register::run(r, install);
    #[cfg(windows)]
    return windows::register::run(r, install);
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        // macOS and iOS: the bundle's Info.plist declares schemes and file types
        let _ = (r, install);
        Ok(())
    }
}

/// Other systems: every request fails.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_arch = "wasm32")))]
struct Unsupported(Handle);

#[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_arch = "wasm32")))]
impl Backend for Unsupported {
    fn dialog(&mut self, id: RequestId, _: DialogKind, _: &FileDialog) {
        self.0.failed(id, "not supported on this system");
    }
    fn notify(&mut self, id: RequestId, _: &Notification) {
        self.0.failed(id, "not supported on this system");
    }
    fn close_notification(&mut self, _: RequestId) {}
    fn open(&mut self, id: RequestId, _: &str) {
        self.0.failed(id, "not supported on this system");
    }
}
