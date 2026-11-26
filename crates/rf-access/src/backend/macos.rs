//! macOS: NSAccessibility (VoiceOver). Not written yet; this is the place.
//!
//! The plan, so the bridge fits the rest when it is written:
//!
//! - VoiceOver talks to the app in-process, on the main thread, through
//!   the `NSAccessibility` protocol of the window's content view. So unlike
//!   AT-SPI there is no bus and no extra thread: the view answers.
//! - The view is `RfView` of `rf-platform` (`RawHandle::AppKit { view, .. }`).
//!   The bridge adds `accessibilityChildren`, `accessibilityHitTest:` and
//!   `accessibilityFocusedUIElement` to it, and makes one small
//!   `NSAccessibilityElement` subclass object per node of the snapshot
//!   (role, label, value, frame, actions), all with `rf-objc`
//!   (`ClassBuilder`, `msg!`).
//! - Changes found by [`crate::diff`] become
//!   `NSAccessibilityPostNotification` calls (focus, value, layout,
//!   announcements).
//! - "A screen reader listens" (`link.set_active(true)`) is the first
//!   `accessibilityChildren` call; `NSWorkspace.isVoiceOverEnabled` tells
//!   when it stops.
//!
//! Only public AppKit API, like the rest of the macOS code.

use crate::{Link, Options, Update};

/// No bridge yet: the app runs without one (see the module docs).
pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let _ = (options, link);
    None
}
