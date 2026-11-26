//! OS backends.
//!
//! Each OS is one module behind one `#[cfg]`, with one function:
//!
//! ```text
//! fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>>
//! ```
//!
//! It starts the backend's own threads (if it needs any) and returns the
//! function the UI thread calls to send it [`Update`]s: a window's
//! snapshot, title and focus, place on the screen, its closing, and quit.
//! It returns None when it cannot run. The backend calls
//! `link.set_active(true)` when a screen reader listens (the UI then sends
//! snapshots), `link.request(window, ..)` for what the screen reader asks,
//! and compares snapshots with [`crate::diff`] to announce changes. What
//! screen readers ask on every OS is answered by the snapshot itself
//! (`Snapshot::relations`, `Snapshot::table`, `TextGeometry`), so a backend
//! only translates. `docs/DESIGN.md` (2.4.4, "Other OSes") lists what the
//! UIA and NSAccessibility backends need; `windows.rs` and `macos.rs` are
//! their places.

use crate::{Link, Options, Update};

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    #[cfg(target_os = "linux")]
    {
        atspi::start(options, link)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start(options, link)
    }
    #[cfg(windows)]
    {
        windows::start(options, link)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (options, link);
        None
    }
}
