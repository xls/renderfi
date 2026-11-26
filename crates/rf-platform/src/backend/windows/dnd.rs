//! Drag and drop through OLE.
//!
//! # Drops into a window
//!
//! Each window registers an `IDropTarget` (a COM object, see `com.rs`).
//! OLE calls it while another program (or one of our own windows) drags
//! over the window:
//!
//! | OLE calls | the app gets | the app answers |
//! |---|---|---|
//! | `DragEnter` | `Event::DragEnter` with the offered MIME types | `accept_drop` |
//! | `DragOver` | `Event::DragMove` | `accept_drop` |
//! | `DragLeave` | `Event::DragLeave` | |
//! | `Drop` | `Event::Drop` with the data of the accepted type | |
//!
//! OLE wants the answer ("copy", "move", "no") as the return value of
//! each call, but the app answers after it saw the event. With fibers
//! (`fiber.rs`) the call hands control to the app and continues when the
//! app asks for events again, so the answer is the app's answer to this
//! very event. Without fibers it is the answer to the event before.
//!
//! # Drags out of a window
//!
//! `start_drag` only stores the request. The message loop then calls
//! `DoDragDrop`, which runs until the user drops or presses Escape, with
//! two objects of ours: the data (`IDataObject`) and the source
//! (`IDropSource`, which says when the drag is over). `Event::DragEnded`
//! tells the app what the target did. It runs in the message loop (not
//! inside `start_drag`) so that a drop on one of our own windows can ask
//! the app as described above.
//!
//! Not done: a drag icon (Windows shows its drag cursors).
//!
//! # When something is wrong
//!
//! `RF_PLATFORM_LOG=1` prints each call. No calls at all: `OleInitialize`
//! or `RegisterDragDrop` failed (printed at start), or the other program
//! runs as administrator and this one does not (Windows blocks drags
//! from lower to higher privilege, and the other way round).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

use super::com::{self, Com};
use super::ffi::*;
use super::formats::{format_etc, format_of, from_windows, global_alloc, global_bytes, mime_of, to_windows};
use super::window::WindowState;
use super::Shared;
use crate::backend::clipboard::{Answer, TextFormat};
use crate::backend::trace;
use crate::{DragAction, Event, MimeData, WindowId, same_mime};

/// The state of a drag over one window.
#[derive(Default)]
pub struct DropState {
    /// The last `accept_drop`: the MIME type and the action. `None`: refuse.
    accepted: RefCell<Option<(String, DragAction)>>,
    /// The formats the dragged data has, with their MIME types.
    offers: RefCell<Vec<(u32, String)>>,
    /// What the source allows (`DROPEFFECT_*` bits).
    allowed: Cell<u32>,
    /// The last pointer position we told the app (device pixels). OLE
    /// calls `DragOver` many times a second, also when nothing moves.
    position: Cell<Option<(i32, i32)>>,
}

fn effect_of(action: DragAction) -> u32 {
    match action {
        DragAction::Copy => DROPEFFECT_COPY,
        DragAction::Move => DROPEFFECT_MOVE,
        DragAction::Link => DROPEFFECT_LINK,
    }
}

fn action_of(effect: u32) -> Option<DragAction> {
    match effect {
        e if e & DROPEFFECT_MOVE != 0 => Some(DragAction::Move),
        e if e & DROPEFFECT_COPY != 0 => Some(DragAction::Copy),
        e if e & DROPEFFECT_LINK != 0 => Some(DragAction::Link),
        _ => None,
    }
}

impl WindowState {
    pub(super) fn accept_drop(&self, mime: Option<&str>, action: DragAction) {
        *self.drop.accepted.borrow_mut() = mime.map(|m| (m.to_string(), action));
    }

    /// The effect to report to OLE: the accepted action if the source
    /// allows it, else a copy if that is allowed, else nothing.
    fn drop_effect(&self) -> u32 {
        let allowed = self.drop.allowed.get();
        match &*self.drop.accepted.borrow() {
            Some((_, action)) if allowed & effect_of(*action) != 0 => effect_of(*action),
            Some(_) => allowed & DROPEFFECT_COPY,
            None => DROPEFFECT_NONE,
        }
    }

    /// A screen position of OLE (device pixels) as device pixels in the
    /// client area.
    fn drop_point(&self, pt: POINT) -> POINT {
        let mut p = pt;
        // SAFETY: `p` is a valid point; a closed window leaves it as it is.
        unsafe { ScreenToClient(self.hwnd(), &mut p) };
        p
    }

    /// Lets the app see the events so far and answer with `accept_drop`
    /// (see the module docs).
    fn ask_app(&self) {
        self.shared.yield_to_app();
    }

    /// Makes the window a drop target. Called once, after creation.
    pub(super) fn register_drop_target(self: &Rc<Self>) {
        let target = Com::create(&DROP_TARGET_VTBL, &IID_IDROPTARGET, DropTarget { window: Rc::downgrade(self) });
        // SAFETY: `target` is a valid IDropTarget. OLE adds its own
        // reference when it registers; ours is released either way.
        unsafe {
            let hr = RegisterDragDrop(self.hwnd(), target);
            if hr != S_OK {
                trace!("window {}: RegisterDragDrop failed ({hr:#x}): no drops into this window", self.id().0);
            }
            com::release(target);
        }
    }

    /// Called at `WM_DESTROY`: OLE lets go of the drop target.
    pub(super) fn revoke_drop_target(&self) {
        // SAFETY: fails harmlessly when nothing is registered.
        unsafe { RevokeDragDrop(self.hwnd()) };
    }
}

/// The data behind our `IDropTarget`. Weak: OLE holds the object until
/// the window is destroyed, and must not keep the window's state alive.
struct DropTarget {
    window: Weak<WindowState>,
}

static DROP_TARGET_VTBL: IDropTargetVtbl =
    IDropTargetVtbl { base: Com::<IDropTargetVtbl, DropTarget>::unknown(), DragEnter: drag_enter, DragOver: drag_over, DragLeave: drag_leave, Drop: drag_drop };

/// The window of the `IDropTarget` that OLE called.
unsafe fn target_window(this: *mut c_void) -> Option<Rc<WindowState>> {
    // SAFETY: OLE passes the object we registered.
    unsafe { Com::<IDropTargetVtbl, DropTarget>::inner(this) }.window.upgrade()
}

/// The formats of dragged data that we can read.
unsafe fn data_offers(data: *mut c_void) -> Vec<(u32, String)> {
    let mut offers: Vec<(u32, String)> = Vec::new();
    // SAFETY: `data` is a live IDataObject. The enumerator is released
    // at the end; a device description that comes with a format
    // (`ptd`) is ours to free.
    unsafe {
        let mut list: *mut c_void = null_mut();
        if (com::vtable::<IDataObjectVtbl>(data).EnumFormatEtc)(data, DATADIR_GET, &mut list) != S_OK || list.is_null() {
            return offers;
        }
        let next = com::vtable::<IEnumFORMATETCVtbl>(list).Next;
        loop {
            let mut format = format_etc(0);
            let mut fetched = 0;
            if next(list, 1, &mut format, &mut fetched) != S_OK || fetched == 0 {
                break;
            }
            if !format.ptd.is_null() {
                CoTaskMemFree(format.ptd);
            }
            let id = format.cfFormat as u32;
            if format.tymed & TYMED_HGLOBAL != 0
                && let Some(mime) = mime_of(id)
                && !offers.iter().any(|(_, m)| same_mime(m, &mime))
            {
                offers.push((id, mime));
            }
        }
        com::release(list);
    }
    offers
}

/// The bytes of one format of dragged data.
unsafe fn data_bytes(data: *mut c_void, format: u32) -> Option<Vec<u8>> {
    let wanted = format_etc(format);
    let mut medium = STGMEDIUM { tymed: 0, data: 0, pUnkForRelease: null_mut() };
    // SAFETY: `data` is a live IDataObject. On success the medium is
    // ours, and ReleaseStgMedium frees it the right way.
    unsafe {
        if (com::vtable::<IDataObjectVtbl>(data).GetData)(data, &wanted, &mut medium) != S_OK {
            return None;
        }
        let bytes = if medium.tymed == TYMED_HGLOBAL && medium.data != 0 { global_bytes(medium.data) } else { None };
        ReleaseStgMedium(&mut medium);
        bytes
    }
}

unsafe extern "system" fn drag_enter(this: *mut c_void, data: *mut c_void, _keys: u32, pt: POINT, effect: *mut u32) -> HRESULT {
    // SAFETY: OLE passes our object, a live data object and a valid
    // `effect` (in: what the source allows; out: what we would do).
    unsafe {
        let Some(win) = target_window(this) else {
            *effect = DROPEFFECT_NONE;
            return S_OK;
        };
        let offers = data_offers(data);
        let mimes: Vec<String> = offers.iter().map(|(_, mime)| mime.clone()).collect();
        trace!("window {}: drag enters with {} readable format(s)", win.id().0, mimes.len());
        *win.drop.offers.borrow_mut() = offers;
        *win.drop.accepted.borrow_mut() = None;
        win.drop.allowed.set(*effect);
        let p = win.drop_point(pt);
        win.drop.position.set(Some((p.x, p.y)));
        let (x, y) = win.to_logical(p.x, p.y);
        win.push(Event::DragEnter { window: win.id(), x, y, mimes });
        win.ask_app();
        *effect = win.drop_effect();
        S_OK
    }
}

unsafe extern "system" fn drag_over(this: *mut c_void, _keys: u32, pt: POINT, effect: *mut u32) -> HRESULT {
    // SAFETY: as in `drag_enter`.
    unsafe {
        let Some(win) = target_window(this) else {
            *effect = DROPEFFECT_NONE;
            return S_OK;
        };
        win.drop.allowed.set(*effect);
        let p = win.drop_point(pt);
        if win.drop.position.replace(Some((p.x, p.y))) != Some((p.x, p.y)) {
            let (x, y) = win.to_logical(p.x, p.y);
            win.push(Event::DragMove { window: win.id(), x, y });
            win.ask_app();
        }
        *effect = win.drop_effect();
        S_OK
    }
}

unsafe extern "system" fn drag_leave(this: *mut c_void) -> HRESULT {
    // SAFETY: OLE passes our object.
    if let Some(win) = unsafe { target_window(this) } {
        trace!("window {}: drag leaves", win.id().0);
        win.drop.position.set(None);
        win.push(Event::DragLeave { window: win.id() });
    }
    S_OK
}

unsafe extern "system" fn drag_drop(this: *mut c_void, data: *mut c_void, _keys: u32, pt: POINT, effect: *mut u32) -> HRESULT {
    // SAFETY: as in `drag_enter`.
    unsafe {
        let Some(win) = target_window(this) else {
            *effect = DROPEFFECT_NONE;
            return S_OK;
        };
        win.drop.allowed.set(*effect);
        win.drop.position.set(None);
        let done = win.drop_effect();
        let accepted = win.drop.accepted.borrow_mut().take();
        let event = match (accepted, action_of(done)) {
            (Some((mime, _)), Some(action)) => {
                // The data of the accepted type, in the app's form.
                let format = win.drop.offers.borrow().iter().find(|(_, m)| same_mime(m, &mime)).map(|(id, _)| *id);
                let bytes = format.and_then(|id| data_bytes(data, id)).and_then(|bytes| from_windows(&mime, &bytes));
                trace!("window {}: drop of {mime}, {:?} bytes", win.id().0, bytes.as_ref().map(Vec::len));
                let p = win.drop_point(pt);
                let (x, y) = win.to_logical(p.x, p.y);
                // Text is UTF-8 already (`from_windows`).
                let text = TextFormat::from_name(&mime).map(|_| TextFormat::Utf8Mime);
                Answer::Drop { window: win.id(), x, y, action, mime, text }.event(bytes)
            }
            // The app refused: for it the drag just went away.
            _ => Event::DragLeave { window: win.id() },
        };
        win.push(event);
        *effect = done;
        S_OK
    }
}

// ---- dragging out ----

/// A drag that `start_drag` asked for and the message loop will run.
pub struct DragOut {
    pub window: WindowId,
    pub data: MimeData,
    pub actions: Vec<DragAction>,
}

/// The data behind our `IDataObject`: each format's number and bytes,
/// ready in Windows' form.
struct DragData {
    items: Vec<(u32, Vec<u8>)>,
}

static DRAG_DATA_VTBL: IDataObjectVtbl = IDataObjectVtbl {
    base: Com::<IDataObjectVtbl, DragData>::unknown(),
    GetData: data_get,
    GetDataHere: data_get_here,
    QueryGetData: data_query,
    GetCanonicalFormatEtc: data_canonical,
    SetData: data_set,
    EnumFormatEtc: data_enum,
    DAdvise: data_advise,
    DUnadvise: data_unadvise,
    EnumDAdvise: data_enum_advise,
};

/// The item that matches what a target asks for.
unsafe fn drag_item<'a>(this: *mut c_void, format: *const FORMATETC) -> Option<&'a (u32, Vec<u8>)> {
    // SAFETY: OLE passes our object and a valid FORMATETC.
    unsafe {
        let wanted = &*format;
        if wanted.tymed & TYMED_HGLOBAL == 0 || wanted.dwAspect != DVASPECT_CONTENT {
            return None;
        }
        Com::<IDataObjectVtbl, DragData>::inner(this).items.iter().find(|(id, _)| *id == wanted.cfFormat as u32)
    }
}

unsafe extern "system" fn data_get(this: *mut c_void, format: *const FORMATETC, medium: *mut STGMEDIUM) -> HRESULT {
    // SAFETY: valid pointers from OLE. The target frees the memory block
    // we hand out (no `pUnkForRelease`).
    unsafe {
        let Some((_, bytes)) = drag_item(this, format) else { return DV_E_FORMATETC };
        let Some(mem) = global_alloc(bytes) else { return E_OUTOFMEMORY };
        *medium = STGMEDIUM { tymed: TYMED_HGLOBAL, data: mem, pUnkForRelease: null_mut() };
        S_OK
    }
}

unsafe extern "system" fn data_query(this: *mut c_void, format: *const FORMATETC) -> HRESULT {
    // SAFETY: valid pointers from OLE.
    if unsafe { drag_item(this, format) }.is_some() { S_OK } else { DV_E_FORMATETC }
}

unsafe extern "system" fn data_enum(this: *mut c_void, direction: u32, out: *mut *mut c_void) -> HRESULT {
    if direction != DATADIR_GET {
        return E_NOTIMPL;
    }
    // SAFETY: our object; the shell copies the list into its enumerator.
    unsafe {
        let formats: Vec<FORMATETC> = Com::<IDataObjectVtbl, DragData>::inner(this).items.iter().map(|(id, _)| format_etc(*id)).collect();
        SHCreateStdEnumFmtEtc(formats.len() as u32, formats.as_ptr(), out)
    }
}

// The rest of IDataObject is for uses we do not offer: data written into
// the caller's memory, data set by the target (the Explorer tries to
// store notes like "Performed DropEffect"), and change notifications.
unsafe extern "system" fn data_get_here(_this: *mut c_void, _format: *const FORMATETC, _medium: *mut STGMEDIUM) -> HRESULT {
    E_NOTIMPL
}
unsafe extern "system" fn data_canonical(_this: *mut c_void, _format: *const FORMATETC, _out: *mut FORMATETC) -> HRESULT {
    E_NOTIMPL
}
unsafe extern "system" fn data_set(_this: *mut c_void, _format: *const FORMATETC, _medium: *const STGMEDIUM, _release: BOOL) -> HRESULT {
    E_NOTIMPL
}
unsafe extern "system" fn data_advise(_this: *mut c_void, _format: *const FORMATETC, _flags: u32, _sink: *mut c_void, _connection: *mut u32) -> HRESULT {
    OLE_E_ADVISENOTSUPPORTED
}
unsafe extern "system" fn data_unadvise(_this: *mut c_void, _connection: u32) -> HRESULT {
    OLE_E_ADVISENOTSUPPORTED
}
unsafe extern "system" fn data_enum_advise(_this: *mut c_void, _out: *mut *mut c_void) -> HRESULT {
    OLE_E_ADVISENOTSUPPORTED
}

static DROP_SOURCE_VTBL: IDropSourceVtbl = IDropSourceVtbl { base: Com::<IDropSourceVtbl, ()>::unknown(), QueryContinueDrag: source_continue, GiveFeedback: source_feedback };

/// OLE asks after every mouse and key change whether the drag goes on.
unsafe extern "system" fn source_continue(_this: *mut c_void, escape_pressed: BOOL, keys: u32) -> HRESULT {
    if escape_pressed != 0 {
        DRAGDROP_S_CANCEL
    } else if keys as WPARAM & (MK_LBUTTON | MK_RBUTTON | MK_MBUTTON) == 0 {
        // every button is up: drop here
        DRAGDROP_S_DROP
    } else {
        S_OK
    }
}

unsafe extern "system" fn source_feedback(_this: *mut c_void, _effect: u32) -> HRESULT {
    DRAGDROP_S_USEDEFAULTCURSORS
}

impl Shared {
    /// Runs a drag out of a window until the user drops or cancels, then
    /// queues `DragEnded`. Called from the message loop.
    pub(super) fn run_drag(&self, drag: DragOut) {
        let items: Vec<(u32, Vec<u8>)> = drag
            .data
            .items
            .iter()
            .filter_map(|item| {
                let format = format_of(&item.mime);
                to_windows(&item.mime, &item.bytes).filter(|_| format != 0).map(|bytes| (format, bytes))
            })
            .collect();
        let mut action = None;
        if !items.is_empty() {
            let allowed = drag.actions.iter().fold(0, |bits, a| bits | effect_of(*a));
            let allowed = if allowed == 0 { DROPEFFECT_COPY } else { allowed };
            trace!("window {}: drag out starts with {} format(s)", drag.window.0, items.len());
            let data = Com::create(&DRAG_DATA_VTBL, &IID_IDATAOBJECT, DragData { items });
            let source = Com::create(&DROP_SOURCE_VTBL, &IID_IDROPSOURCE, ());
            let mut effect = DROPEFFECT_NONE;
            // SAFETY: both objects are valid and released after the call.
            // DoDragDrop runs its own message loop and returns when the
            // drag is over.
            let result = unsafe {
                let result = DoDragDrop(data, source, allowed, &mut effect);
                com::release(data);
                com::release(source);
                result
            };
            trace!("window {}: drag out ended: result {result:#x}, effect {effect}", drag.window.0);
            if result == DRAGDROP_S_DROP {
                action = action_of(effect);
            }
        }
        self.push(Event::DragEnded { window: drag.window, action });
    }
}
