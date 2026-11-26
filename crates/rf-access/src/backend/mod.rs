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
//! snapshots with [`crate::diff`] to announce changes. A new OS is a new
//! module and one block here. Windows (UIA) has its module with the plan
//! (`uia.rs`), not the code yet; macOS (NSAccessibility) comes later.

use crate::{Link, Options, Update};

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "windows")]
mod uia;
#[cfg(target_os = "macos")]
mod macos;

pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    #[cfg(target_os = "linux")]
    {
        atspi::start(options, link)
    }
    #[cfg(target_os = "windows")]
    {
        uia::start(options, link)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start(options, link)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (options, link);
        None
    }
}
