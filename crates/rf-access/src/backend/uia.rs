//! Windows: UI Automation (UIA), for Narrator, NVDA and JAWS.
//!
//! Not written yet: [`start`] says "cannot run", so the bridge stays off
//! and costs nothing (like on a Linux desktop without a screen reader).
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
//!    `IRawElementProviderFragment`, `IRawElementProviderFragmentRoot`),
//!    built from the last [`crate::Snapshot`]: one provider per node, by
//!    the node's `AccessId`. COM objects by hand, as in
//!    `rf-platform/src/backend/windows/com.rs`.
//! 3. Actions (`IInvokeProvider`, `IValueProvider`, `IToggleProvider`,
//!    `ISelectionItemProvider`, text through `ITextProvider`) become
//!    `link.request(..)`, exactly as the AT-SPI backend does.
//! 4. Changes between two snapshots ([`crate::diff`]) become
//!    `UiaRaiseAutomationEvent`, `UiaRaiseAutomationPropertyChangedEvent`
//!    and `UiaRaiseStructureChangedEvent`.
//! 5. `link.set_active(true)` when the first `WM_GETOBJECT` arrives (a
//!    screen reader listens), so apps without one pay nothing.
//!
//! UIA calls providers on the UI thread (the thread of the window), so
//! unlike AT-SPI this backend needs no thread of its own.

use crate::{Link, Options, Update};

/// Starts the UIA backend. `None`: it cannot run (see the module docs).
pub(crate) fn start(_options: Options, _link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    None
}
