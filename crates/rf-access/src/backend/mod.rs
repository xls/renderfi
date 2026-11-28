//! OS backends.
//!
//! Each OS is one module behind one `#[cfg]`, with one function:
//!
//! ```text
//! fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>>
//! ```
//!
//! It starts the backend (and its own threads, if it needs any) and
//! returns the function the UI thread calls to send it [`Update`]s: a
//! window's snapshot, title and focus, place on the screen, OS window,
//! its closing, and quit. It returns None when it cannot run. The backend
//! calls `link.set_active(true)` when a screen reader listens (the UI then
//! sends snapshots), `link.request(window, ..)` for what the screen reader
//! asks, and compares snapshots with [`crate::diff`] to announce changes.
//! What screen readers ask on every OS is answered by the snapshot itself
//! (`Snapshot::relations`, `Snapshot::table`, `TextGeometry`), so a backend
//! only translates.
//!
//! - `atspi`: Linux. A worker thread owns the state; D-Bus on its threads.
//! - `uia`: Windows. Answers on the UI thread (`WM_GETOBJECT`).
//! - `macos`: NSAccessibility. Answers on the UI thread (the main thread).
//! - `web`: a hidden DOM copy of the tree in the page (WebAssembly).
//!
//! The last three keep the windows in a [`local::Local`]. What each of
//! them says for a node (roles, patterns, attributes, events) is in a
//! `*_map` module that has no OS code, so it is tested on every OS.

use crate::{Link, Options, Update};

#[cfg(target_os = "linux")]
mod atspi;
// (each backend that answers in the process uses a different part of it;
// on Linux only the tests of the other backends do)
#[cfg(any(target_os = "windows", target_os = "macos", target_arch = "wasm32", test))]
#[allow(dead_code)]
pub(crate) mod local;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod macos_map;
#[cfg(target_os = "windows")]
mod uia;
#[cfg(any(target_os = "windows", test))]
pub(crate) mod uia_map;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod web_map;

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
    #[cfg(target_arch = "wasm32")]
    {
        web::start(options, link)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos", target_arch = "wasm32")))]
    {
        let _ = (options, link);
        None
    }
}
