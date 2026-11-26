//! OS backends.
//!
//! Each OS is one module behind one `#[cfg]`, with one function:
//!
//! ```text
//! fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>>
//! ```
//!
//! It starts the backend's own threads and returns the function the UI
//! thread calls to send it [`Update`]s (snapshots, window changes, quit),
//! or None when it cannot run. The backend calls `link.set_active(true)`
//! when a screen reader listens (the UI then sends snapshots),
//! `link.request(..)` for what the screen reader asks, and compares
//! snapshots with [`crate::diff`] to announce changes. A Windows (UIA) or
//! macOS (NSAccessibility) backend is a new module and one line here.

use crate::{Link, Options, Update};

#[cfg(target_os = "linux")]
mod atspi;

pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    #[cfg(target_os = "linux")]
    {
        atspi::start(options, link)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (options, link);
        None
    }
}
