//! Selections for X11: the clipboard (`CLIPBOARD`), the primary selection
//! (`PRIMARY`, middle-click paste) and `XdndSelection` (the data of a drag
//! we started). Formats are atoms named by MIME types, plus the old text
//! names; `clipboard.rs` does the format negotiation for all backends.
//!
//! A hidden helper window owns the selections and receives pasted data, so
//! they do not depend on which app window is open.
//!
//! - Owner: we answer `SelectionRequest` for `TARGETS` and every name of
//!   `clipboard::offer_targets`. Data up to [`Conn::incr_chunk`] bytes is
//!   written in one property. Larger data is sent with INCR: the property
//!   first holds its size (type `INCR`); each time the requestor deletes
//!   the property we write the next chunk, and an empty chunk ends it.
//!   Several INCR sends can run at once (one per requestor and property).
//! - Paste: ask for `TARGETS`, pick the format (`clipboard::pick`), ask for
//!   it. Large data in INCR steps is read the same way the other way round. If the owner refuses `TARGETS`,
//!   text requests ask for `UTF8_STRING` directly. A drop asks for the
//!   accepted format of `XdndSelection` at once. One transfer runs at a
//!   time; others wait in a queue. All of it is driven by events; nothing
//!   waits. A transfer that takes longer than [`PASTE_TIMEOUT`] (since the
//!   last data) ends without data. Each request gets exactly one answer.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_int, c_long, c_uchar, c_ulong};
use std::ptr;
use rf_util::time::Instant;

use super::Conn;
use super::ffi::*;
use super::xdnd::IncrChunks;
use crate::backend::clipboard::{Answer, PASTE_TIMEOUT, Pick, TextFormat, Want, answer_from, offer_targets, pick, serve};
use crate::backend::trace;
use crate::{MimeData, Selection, WindowId};

/// Atoms the selections use.
pub struct Atoms {
    pub clipboard: Atom,
    pub primary: Atom,
    pub targets: Atom,
    pub incr: Atom,
    /// Our property on the helper window that pasted data goes into.
    pub property: Atom,
    pub utf8_string: Atom,
}

/// Which of our owned selections: clipboard, primary, the drag's data.
pub const OWNED: usize = 3;
pub const DND: usize = 2;

fn slot(selection: Selection) -> usize {
    match selection {
        Selection::Clipboard => 0,
        Selection::Primary => 1,
    }
}

/// What a running transfer waits for.
enum Stage {
    /// The list of formats; then pick one for `Want`.
    Targets(Want),
    Data(Answer),
    /// INCR transfer: chunks come as property changes.
    Incr(Answer, Vec<u8>),
}

/// After a drop's data arrived: tell the source.
pub struct DropDone {
    /// Our window that took the drop.
    pub target: XID,
    /// The source window.
    pub source: XID,
    pub action: Atom,
}

pub struct Transfer {
    /// Who asked, and for which selection (for the answer).
    window: WindowId,
    asked: Selection,
    selection: Atom,
    /// The first target to convert to.
    first: Atom,
    time: c_ulong,
    stage: Stage,
    deadline: Instant,
    drop: Option<DropDone>,
}

/// Data we send in INCR steps.
struct IncrOut {
    requestor: XID,
    property: Atom,
    /// The type of the data (the requested target).
    target: Atom,
    chunks: IncrChunks,
    deadline: Instant,
}

/// Transfers: the running one and those waiting, and our INCR sends.
#[derive(Default)]
pub struct Transfers {
    running: Option<Transfer>,
    waiting: VecDeque<Transfer>,
    sending: Vec<IncrOut>,
}

/// A property read from a window.
pub struct Property {
    pub kind: Atom,
    pub format: c_int,
    pub bytes: Vec<u8>,
}

impl Property {
    /// The items of a format 32 property (atoms, windows, numbers).
    pub fn longs(&self) -> Vec<c_ulong> {
        if self.format != 32 {
            return Vec::new();
        }
        self.bytes.as_chunks::<{ size_of::<c_ulong>() }>().0.iter().map(|c| c_ulong::from_ne_bytes(*c)).collect()
    }
}

impl Conn {
    /// The atom of a name, interned once.
    pub(super) fn atom(&self, name: &str) -> Atom {
        if let Some(&a) = self.atom_ids.borrow().get(name) {
            return a;
        }
        let c = CString::new(name.replace('\0', "")).unwrap_or_default();
        // SAFETY: open display, valid C string.
        let a = unsafe { (self.x.XInternAtom)(self.display, c.as_ptr(), 0) };
        self.atom_ids.borrow_mut().insert(name.to_string(), a);
        self.atom_names.borrow_mut().insert(a, name.to_string());
        a
    }

    /// The name of an atom, looked up once. Empty for a bad atom.
    pub(super) fn atom_name(&self, atom: Atom) -> String {
        if let Some(n) = self.atom_names.borrow().get(&atom) {
            return n.clone();
        }
        // SAFETY: open display. A bad atom gives null (and an X error
        // that Xlib prints); the string is freed with XFree.
        let name = unsafe {
            let p = (self.x.XGetAtomName)(self.display, atom);
            if p.is_null() {
                String::new()
            } else {
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                (self.x.XFree)(p.cast());
                s
            }
        };
        self.atom_names.borrow_mut().insert(atom, name.clone());
        self.atom_ids.borrow_mut().insert(name.clone(), atom);
        name
    }

    fn selection_atom(&self, selection: Selection) -> Atom {
        match selection {
            Selection::Clipboard => self.atoms.clipboard,
            Selection::Primary => self.atoms.primary,
        }
    }

    /// The owned data slot of a selection atom.
    fn owned_slot(&self, selection: Atom) -> Option<usize> {
        match selection {
            s if s == self.atoms.clipboard => Some(0),
            s if s == self.atoms.primary => Some(1),
            s if s == self.dnd.selection => Some(DND),
            _ => None,
        }
    }

    /// Makes the helper own `selection` with `data` (or gives it up when
    /// `data` is `None`). Returns true when we own it now.
    pub(super) fn own(&mut self, slot: usize, selection: Atom, data: Option<MimeData>) -> bool {
        let owner = if data.is_some() { self.helper } else { 0 };
        // SAFETY: open display and our own helper window.
        let now = unsafe {
            (self.x.XSetSelectionOwner)(self.display, selection, owner, self.last_time);
            (self.x.XGetSelectionOwner)(self.display, selection)
        };
        let ours = data.is_some() && now == self.helper;
        self.owned[slot] = if ours { data } else { None };
        self.flush();
        ours
    }

    pub(super) fn set_selection(&mut self, selection: Selection, data: MimeData) {
        let data = (!data.is_empty()).then_some(data);
        let atom = self.selection_atom(selection);
        if data.is_none() && self.owned[slot(selection)].is_none() {
            return;
        }
        self.own(slot(selection), atom, data);
    }

    pub(super) fn request_selection(&mut self, window: WindowId, selection: Selection, want: Want) {
        if let Some(data) = &self.owned[slot(selection)] {
            let ev = answer_from(data, window, selection, &want);
            self.events.push(ev);
            return;
        }
        let atom = self.selection_atom(selection);
        // SAFETY: open display.
        let owner = unsafe { (self.x.XGetSelectionOwner)(self.display, atom) };
        if owner == 0 {
            self.events.push(Answer::for_want(window, selection, &want).event(None));
            return;
        }
        let t = Transfer {
            window,
            asked: selection,
            selection: atom,
            first: self.atoms.targets,
            time: self.last_time,
            stage: Stage::Targets(want),
            deadline: Instant::now(),
            drop: None,
        };
        self.start(t);
    }

    /// Asks the owner of `XdndSelection` for the dropped data.
    pub(super) fn request_drop(&mut self, target: Atom, time: c_ulong, answer: Answer, done: DropDone) {
        let t = Transfer {
            window: answer.window(),
            asked: Selection::Clipboard,
            selection: self.dnd.selection,
            first: target,
            time,
            stage: Stage::Data(answer),
            deadline: Instant::now(),
            drop: Some(done),
        };
        self.start(t);
    }

    /// Runs a transfer now, or queues it behind the running one.
    fn start(&mut self, mut t: Transfer) {
        if self.transfers.running.is_some() {
            self.transfers.waiting.push_back(t);
            return;
        }
        t.deadline = Instant::now() + PASTE_TIMEOUT;
        self.convert(t.selection, t.first, t.time);
        self.transfers.running = Some(t);
    }

    /// Asks the owner to put `selection` as `target` into our property.
    fn convert(&self, selection: Atom, target: Atom, time: c_ulong) {
        // SAFETY: open display, our own helper window.
        unsafe { (self.x.XConvertSelection)(self.display, selection, target, self.atoms.property, self.helper, time) };
        self.flush();
    }

    /// Ends the running transfer with `bytes` and starts the next one.
    fn finish(&mut self, bytes: Option<Vec<u8>>) {
        let Some(t) = self.transfers.running.take() else { return };
        trace!("x11: transfer done, {} bytes", bytes.as_ref().map_or(0, |b| b.len()));
        let ok = bytes.is_some();
        let answer = match t.stage {
            // no format was picked: answer as the request asked
            Stage::Targets(want) => Answer::for_want(t.window, t.asked, &want),
            Stage::Data(answer) | Stage::Incr(answer, _) => answer,
        };
        self.events.push(answer.event(bytes));
        if let Some(done) = t.drop {
            self.send_finished(&done, ok);
        }
        if let Some(next) = self.transfers.waiting.pop_front() {
            self.start(next);
        }
    }

    /// Ends the running transfer without data.
    fn fail(&mut self) {
        self.finish(None);
    }

    /// When the next transfer gives up (a paste, a drop, an INCR send).
    pub(super) fn transfer_deadline(&self) -> Option<Instant> {
        let t = &self.transfers;
        t.running.iter().map(|t| t.deadline).chain(t.sending.iter().map(|s| s.deadline)).min()
    }

    pub(super) fn expire_transfer(&mut self, now: Instant) {
        if self.transfers.running.as_ref().is_some_and(|t| now >= t.deadline) {
            self.fail();
        }
        // a requestor that stopped reading (or went away)
        while let Some(i) = self.transfers.sending.iter().position(|s| now >= s.deadline) {
            trace!("x11: INCR send gave up");
            self.end_incr(i);
        }
    }

    /// Starts sending `bytes` in INCR steps: the property gets the size,
    /// and the requestor's property changes tell us when to go on.
    fn start_incr(&mut self, requestor: XID, property: Atom, target: Atom, bytes: Vec<u8>) {
        self.transfers.sending.retain(|s| (s.requestor, s.property) != (requestor, property));
        let chunks = IncrChunks::new(bytes, self.incr_chunk);
        let size = chunks.len() as c_long;
        trace!("x11: sending {size} bytes with INCR");
        // The requestor is another app's window: it may be gone (trapped).
        // SAFETY: open display; one format 32 item that lives across the call.
        let started = self.trap(|| unsafe {
            if requestor != self.helper {
                (self.x.XSelectInput)(self.display, requestor, PROPERTY_CHANGE_MASK);
            }
            let size_ptr = (&size as *const c_long).cast();
            (self.x.XChangeProperty)(self.display, requestor, property, self.atoms.incr, 32, PROP_MODE_REPLACE, size_ptr, 1);
        });
        let deadline = Instant::now() + PASTE_TIMEOUT;
        let s = IncrOut { requestor, property, target, chunks, deadline };
        if started.is_some() {
            self.transfers.sending.push(s);
        } else {
            self.unwatch(&s);
        }
    }

    /// Ends INCR send `i`.
    fn end_incr(&mut self, i: usize) {
        let s = self.transfers.sending.remove(i);
        self.unwatch(&s);
    }

    /// Stops watching the requestor of an ended INCR send, when no other
    /// send needs it.
    fn unwatch(&self, s: &IncrOut) {
        let watched = s.requestor == self.helper || self.transfers.sending.iter().any(|o| o.requestor == s.requestor);
        if !watched {
            // SAFETY: open display; a window that is gone is fine (trapped).
            self.trap(|| unsafe { (self.x.XSelectInput)(self.display, s.requestor, 0) });
        }
    }

    /// `PropertyNotify` that may belong to an INCR send: the requestor
    /// deleted the property, so the next chunk goes in. True when used.
    pub(super) fn on_incr_property(&mut self, ev: &XPropertyEvent) -> bool {
        if ev.state != PROPERTY_DELETE {
            return false;
        }
        let Some(i) = self.transfers.sending.iter().position(|s| s.requestor == ev.any.window && s.property == ev.atom) else {
            return false;
        };
        // taken out while its chunk is written (`trap` borrows all of us)
        let mut s = self.transfers.sending.swap_remove(i);
        let (requestor, property, target) = (s.requestor, s.property, s.target);
        let go_on = match s.chunks.next_chunk() {
            // SAFETY: open display; `chunk` lives across the call and Xlib
            // copies it into the request. The requestor may be gone (trapped).
            Some(chunk) => self
                .trap(|| unsafe {
                    (self.x.XChangeProperty)(self.display, requestor, property, target, 8, PROP_MODE_REPLACE, chunk.as_ptr(), chunk.len() as c_int)
                })
                .is_some_and(|_| !chunk.is_empty()),
            None => false,
        };
        if go_on {
            s.deadline = Instant::now() + PASTE_TIMEOUT;
            self.transfers.sending.push(s);
        } else {
            self.unwatch(&s);
        }
        true
    }

    /// Reads (and deletes, if `delete`) a property of a window.
    pub(super) fn get_property(&self, window: XID, property: Atom, delete: bool) -> Option<Property> {
        let (mut kind, mut format, mut items, mut after) = (0 as Atom, 0 as c_int, 0 as c_ulong, 0 as c_ulong);
        let mut data: *mut c_uchar = ptr::null_mut();
        // SAFETY: open display; all out pointers are valid. The length is
        // in 32-bit units and asks for everything at once.
        unsafe {
            let status = (self.x.XGetWindowProperty)(
                self.display,
                window,
                property,
                0,
                c_long::MAX / 8,
                delete as c_int,
                ANY_PROPERTY_TYPE,
                &mut kind,
                &mut format,
                &mut items,
                &mut after,
                &mut data,
            );
            if status != 0 {
                return None;
            }
            // Format 32 data is an array of C longs.
            let unit = match format {
                8 => 1,
                16 => 2,
                32 => size_of::<c_long>(),
                _ => 0,
            };
            let bytes = if data.is_null() || unit == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(data, items as usize * unit).to_vec()
            };
            if !data.is_null() {
                (self.x.XFree)(data.cast());
            }
            Some(Property { kind, format, bytes })
        }
    }

    fn take_property(&self) -> Option<Property> {
        self.get_property(self.helper, self.atoms.property, true)
    }

    /// `SelectionNotify`: the owner answered a `convert`.
    pub(super) fn on_selection_notify(&mut self, ev: &XSelectionEvent) {
        let Some(t) = &self.transfers.running else { return };
        if ev.selection != t.selection {
            return;
        }
        let selection = t.selection;
        let asked_targets = matches!(t.stage, Stage::Targets(_));
        if ev.property == 0 {
            // Refused. Without TARGETS, text requests try UTF8_STRING.
            let text = match &t.stage {
                Stage::Targets(Want::Text) => true,
                Stage::Targets(Want::Mimes(m)) => m.iter().any(|m| crate::same_mime(m, crate::mime::TEXT)),
                _ => false,
            };
            if asked_targets && text {
                let p = Pick { offer: (), mime: crate::mime::TEXT.into(), text: Some(TextFormat::Utf8String) };
                self.picked(&p);
                self.convert(selection, self.atoms.utf8_string, self.last_time);
            } else {
                self.fail();
            }
            return;
        }
        let Some(prop) = self.take_property() else { return self.fail() };
        let stage = self.transfers.running.as_ref().map(|t| &t.stage);
        match stage {
            Some(Stage::Targets(want)) => {
                let want = want.clone();
                let offers: Vec<(Atom, String)> = if prop.kind == XA_ATOM {
                    prop.longs().into_iter().map(|a| (a as Atom, self.atom_name(a as Atom))).collect()
                } else {
                    Vec::new()
                };
                match pick(&offers, |o| o.1.as_str(), &want) {
                    Some(p) => {
                        let atom = p.offer.0;
                        self.picked(&p);
                        self.convert(selection, atom, self.last_time);
                    }
                    None => self.fail(),
                }
            }
            Some(Stage::Data(_)) => {
                if prop.kind == self.atoms.incr {
                    // Deleting the property (done by take_property) starts
                    // the INCR transfer.
                    if let Some(t) = &mut self.transfers.running
                        && let Stage::Data(a) = std::mem::replace(&mut t.stage, Stage::Targets(Want::Text))
                    {
                        t.stage = Stage::Incr(a, Vec::new());
                    }
                    self.flush();
                } else {
                    self.finish(Some(prop.bytes));
                }
            }
            _ => {}
        }
    }

    /// A format was picked for the running request: its answer is known.
    fn picked<T>(&mut self, p: &Pick<T>) {
        let Some(t) = &mut self.transfers.running else { return };
        let Stage::Targets(want) = &t.stage else { return };
        t.stage = Stage::Data(Answer::for_pick(t.window, t.asked, want, p));
    }

    /// `PropertyNotify` on the helper window: the next INCR chunk.
    pub(super) fn on_property_notify(&mut self, ev: &XPropertyEvent) {
        if ev.atom != self.atoms.property || ev.state != PROPERTY_NEW_VALUE {
            return;
        }
        if !matches!(self.transfers.running.as_ref().map(|t| &t.stage), Some(Stage::Incr(..))) {
            return;
        }
        let chunk = self.take_property().map(|p| p.bytes).unwrap_or_default();
        self.flush();
        let Some(Transfer { stage: Stage::Incr(_, buf), deadline, .. }) = &mut self.transfers.running else { return };
        if chunk.is_empty() {
            // An empty chunk ends the transfer.
            let bytes = std::mem::take(buf);
            self.finish(Some(bytes));
        } else {
            buf.extend_from_slice(&chunk);
            *deadline = Instant::now() + PASTE_TIMEOUT;
        }
    }

    /// `SelectionRequest`: another app (or we) pastes or drops from us.
    pub(super) fn on_selection_request(&mut self, r: &XSelectionRequestEvent) {
        let a = &self.atoms;
        // Old clients give no property: use the target name.
        let property = if r.property == 0 { r.target } else { r.property };
        let data = self.owned_slot(r.selection).and_then(|s| self.owned[s].as_ref());
        let mut incr = None;
        // SAFETY: open display. The property data is `n` items of the
        // given format and lives across the call; Xlib copies it.
        let ok = unsafe {
            match data {
                Some(data) if r.target == a.targets => {
                    let mut list: Vec<c_long> = vec![a.targets as c_long];
                    list.extend(offer_targets(data).iter().map(|n| self.atom(n) as c_long));
                    let (ptr, n) = (list.as_ptr().cast(), list.len() as c_int);
                    (self.x.XChangeProperty)(self.display, r.requestor, property, XA_ATOM, 32, PROP_MODE_REPLACE, ptr, n);
                    true
                }
                Some(data) => match serve(data, &self.atom_name(r.target)) {
                    Some(bytes) if bytes.len() <= self.incr_chunk => {
                        let (ptr, n) = (bytes.as_ptr(), bytes.len() as c_int);
                        (self.x.XChangeProperty)(self.display, r.requestor, property, r.target, 8, PROP_MODE_REPLACE, ptr, n);
                        true
                    }
                    // too large for one request: INCR (old clients that
                    // give no property cannot do it)
                    Some(bytes) if r.property != 0 => {
                        incr = Some(bytes.into_owned());
                        true
                    }
                    _ => false,
                },
                None => false,
            }
        };
        if let Some(bytes) = incr {
            self.start_incr(r.requestor, property, r.target, bytes);
        }
        let mut reply = XEvent { pad: [0; 24] };
        reply.selection = XSelectionEvent {
            any: XAnyEvent { type_: SELECTION_NOTIFY, serial: 0, send_event: 1, display: self.display, window: r.requestor },
            selection: r.selection,
            target: r.target,
            property: if ok { property } else { 0 },
            time: r.time,
        };
        // SAFETY: open display; `reply` is a complete event.
        unsafe { (self.x.XSendEvent)(self.display, r.requestor, 0, 0, &mut reply) };
        self.flush();
    }

    /// `SelectionClear`: another app owns the selection now.
    pub(super) fn on_selection_clear(&mut self, ev: &XSelectionClearEvent) {
        if let Some(s) = self.owned_slot(ev.selection) {
            self.owned[s] = None;
        }
    }
}

pub const fn owned_none() -> [Option<MimeData>; OWNED] {
    [None, None, None]
}
