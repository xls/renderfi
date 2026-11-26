//! Windows: UI Automation (Narrator, NVDA, JAWS). Not written yet; this is
//! the place.
//!
//! The plan, so the bridge fits the rest when it is written (the full list
//! is in `docs/DESIGN.md`, 2.4.4, "Other OSes"):
//!
//! - A window answers `WM_GETOBJECT` (`UiaRootObjectId`) with
//!   `UiaReturnRawElementProvider`. rf-platform's Win32 backend (not
//!   written yet) hands that message to a hook this backend installs.
//! - UIA calls the providers on its own threads, so they answer from the
//!   last snapshot of their window behind a lock, as the AT-SPI worker
//!   does; nothing waits for the UI thread.
//! - One `IRawElementProviderFragmentRoot` per window
//!   (`Update::Snapshot(key, ..)`), one `IRawElementProviderFragment` per
//!   item, with the patterns that match: Invoke, Toggle, RangeValue
//!   (`SetValue` makes `Request::SetValue`), Value, Text and TextRange
//!   (`TextGeometry`), SelectionItem, Selection, ExpandCollapse, Grid,
//!   GridItem, Table and TableItem (`Snapshot::table`). `LabeledBy`,
//!   `DescribedBy` and `ControllerFor` come from `Snapshot::relations`.
//! - What a screen reader asks to do goes through
//!   `link.request(window, ..)`, so apps get the same actions as on Linux.
//! - Changes found by [`crate::diff`] become `UiaRaiseAutomationEvent`,
//!   `UiaRaisePropertyChangedEvent` and `UiaRaiseStructureChangedEvent`.
//! - "A screen reader listens" (`link.set_active(true)`) is the first
//!   `WM_GETOBJECT` for UIA, or `UiaClientsAreListening`.
//! - Rectangles are screen pixels (`ClientToScreen` of the window).
//!
//! COM through raw vtables, like the rest of the Windows code: no crates.

use crate::{Link, Options, Update};

/// No bridge yet: the app runs without one (see the module docs).
pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let _ = (options, link);
    None
}
