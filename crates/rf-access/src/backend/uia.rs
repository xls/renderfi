//! Windows: UI Automation (UIA), for Narrator, NVDA and JAWS.
//!
//! Not written yet: [`start`] says "cannot run", so the bridge stays off
//! and costs nothing (like on a Linux desktop without a screen reader).
//! `docs/DESIGN.md` (2.4.4, "Other OSes") has the same plan.
//!
//! # Plan
//!
//! UIA asks a window for its accessibility tree with the `WM_GETOBJECT`
//! message. The answer is a COM object (a "provider"); UIA then calls the
//! provider for the children, names, roles and actions of each node.
//!
//! 1. `rf-platform` gets a small general hook: a callback that the window
//!    procedure calls for `WM_GETOBJECT` (and the window's `HWND` is in
//!    `RawHandle::Win32` already). [`crate::Options`] carries what the
//!    hook needs.
//! 2. This module answers the hook with `UiaReturnRawElementProvider` and
//!    a root provider (`IRawElementProviderSimple`,
//!    `IRawElementProviderFragment`, `IRawElementProviderFragmentRoot`)
//!    per window of the bridge (`Update::Snapshot(key, ..)`), built from
//!    that window's last [`crate::Snapshot`]: one provider per item, by
//!    its `AccessId`. COM objects by hand, as in
//!    `rf-platform/src/backend/windows/com.rs`.
//! 3. Patterns from the snapshot: Invoke and Toggle (actions), RangeValue
//!    (`SetValue` makes `Request::SetValue`), Value, Text and TextRange
//!    (`TextGeometry` for the character boxes and lines), SelectionItem
//!    and Selection, ExpandCollapse, Grid, GridItem, Table and TableItem
//!    (`Snapshot::table`). `LabeledBy`, `DescribedBy` and `ControllerFor`
//!    come from `Snapshot::relations`. What a screen reader asks to do
//!    becomes `link.request(window, ..)`, exactly as the AT-SPI backend
//!    does, so apps get the same actions.
//! 4. Changes between two snapshots ([`crate::diff`]) become
//!    `UiaRaiseAutomationEvent`, `UiaRaiseAutomationPropertyChangedEvent`
//!    and `UiaRaiseStructureChangedEvent`.
//! 5. `link.set_active(true)` when the first `WM_GETOBJECT` arrives (a
//!    screen reader listens), so apps without one pay nothing.
//! 6. Rectangles are screen pixels: Win32 knows where a window is
//!    (`ClientToScreen`).
//!
//! With `ProviderOptions_UseComThreading`, UIA calls the providers on the
//! window's thread (the UI thread), so this backend needs no thread of
//! its own; the providers answer from the last snapshot, never by asking
//! the UI.

use crate::{Link, Options, Update};

/// Starts the UIA backend. `None`: it cannot run (see the module docs).
pub(crate) fn start(_options: Options, _link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    None
}
