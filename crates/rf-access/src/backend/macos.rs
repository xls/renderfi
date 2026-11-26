//! macOS: NSAccessibility (VoiceOver). Not written yet; this is the place.
//!
//! The plan, so the bridge fits the rest when it is written (the full list
//! is in `docs/DESIGN.md`, 2.4.4, "Other OSes"):
//!
//! - VoiceOver talks to the app in-process, on the main thread, through
//!   the `NSAccessibility` protocol of the window's content view. So unlike
//!   AT-SPI there is no bus and no worker thread: the view answers, from
//!   the last snapshot of its window, kept on the UI thread.
//! - The view is `RfView` of `rf-platform` (`RawHandle::AppKit { view, .. }`).
//!   The bridge adds `accessibilityChildren`, `accessibilityHitTest:` and
//!   `accessibilityFocusedUIElement` to it, and makes one small
//!   `NSAccessibilityElement` subclass object per item of the snapshot
//!   (role, label, value, frame, actions, relations, table rows and
//!   columns from `Snapshot::table`, text ranges from `TextGeometry`), all
//!   with `rf-objc` (`ClassBuilder`, `msg!`). Each window of the bridge
//!   (`Update::Snapshot(key, ..)`) is one view.
//! - What VoiceOver asks to do goes through `link.request(window, ..)` as
//!   on Linux, so apps get the same actions.
//! - Changes found by [`crate::diff`] become
//!   `NSAccessibilityPostNotification` calls (focus, value, layout,
//!   announcements).
//! - "A screen reader listens" (`link.set_active(true)`) is the first
//!   `accessibilityChildren` call; `NSWorkspace.isVoiceOverEnabled` tells
//!   when it stops.
//! - Frames are in screen points with y up: `NSWindow
//!   convertRectToScreen:` of the item's window rectangle.
//!
//! Only public AppKit API, like the rest of the macOS code.

use crate::{Link, Options, Update};

/// No bridge yet: the app runs without one (see the module docs).
pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let _ = (options, link);
    None
}
