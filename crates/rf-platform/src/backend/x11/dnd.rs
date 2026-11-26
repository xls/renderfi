//! XDND for X11: drops into our windows (target) and drags out of them
//! (source). The messages are built and read in `xdnd.rs`; the data moves
//! through selections (`selection.rs`).
//!
//! Target: every window has `XdndAware` = 5. The first `XdndPosition`
//! after `XdndEnter` sends `DragEnter`, the next ones `DragMove`. Each is
//! answered at once with `XdndStatus` from the window's last
//! `accept_drop`; a later `accept_drop` sends a new status. On `XdndDrop`
//! the accepted format is read from `XdndSelection`, then `Drop` goes to
//! the app and `XdndFinished` to the source.
//!
//! Source: `start_drag` owns `XdndSelection` and grabs the pointer. Moves
//! look for the `XdndAware` window under the pointer and send it enter,
//! position and leave. The button release drops (if the target accepted)
//! and `XdndFinished` ends the drag with `DragEnded`. Escape cancels. The
//! source window gets no pointer events meanwhile. There is no drag icon.

use std::ffi::{c_int, c_long, c_uint, c_ulong};
use std::time::Instant;

use super::ffi::*;
use super::selection::{DND, DropDone};
use super::xdnd::{self, Data, MAX_TYPES, VERSION};
use super::Conn;
use crate::backend::clipboard::{Answer, PASTE_TIMEOUT, Want, offer_targets, pick};
use crate::backend::trace;
use crate::{CursorIcon, DragAction, Event, MimeData, WindowId};

/// A drag from another app (or from us) over one of our windows.
pub struct DropIn {
    source: XID,
    xwin: XID,
    window: WindowId,
    version: u32,
    /// Offered types: atom and name.
    types: Vec<(Atom, String)>,
    /// `DragEnter` was sent.
    entered: bool,
    /// Logical position of the last `XdndPosition`.
    pos: (f32, f32),
    /// The action the source asked for.
    source_action: DragAction,
    /// The last status we sent: accepted, action atom.
    sent: Option<(bool, Atom)>,
}

/// A drag we started.
pub struct DragOut {
    window: WindowId,
    xwin: XID,
    actions: Vec<DragAction>,
    types: Vec<Atom>,
    /// The `XdndAware` window under the pointer and its version.
    target: Option<(XID, u32)>,
    /// The target's last status: `Some(action)` when it accepts.
    accepted: Option<DragAction>,
    /// A position was sent and its status has not come yet.
    waiting: bool,
    /// The newest pointer position not sent yet (root, time).
    pending: Option<(i32, i32, c_ulong)>,
    /// After the drop: wait for `XdndFinished` until then.
    dropped: Option<Instant>,
}

impl Conn {
    fn send_dnd(&self, to: XID, message: Atom, data: Data) {
        let mut ev = XEvent { pad: [0; 24] };
        ev.client = XClientMessageEvent {
            any: XAnyEvent { type_: CLIENT_MESSAGE, serial: 0, send_event: 1, display: self.display, window: to },
            message_type: message,
            format: 32,
            data,
        };
        // SAFETY: open display, a complete event.
        unsafe { (self.x.XSendEvent)(self.display, to, 0, 0, &mut ev) };
        self.flush();
    }

    /// Marks a window as a drop target.
    pub(super) fn set_dnd_aware(&self, window: XID) {
        let version: c_long = VERSION as c_long;
        // SAFETY: open display, our window; one format 32 item.
        unsafe {
            (self.x.XChangeProperty)(self.display, window, self.dnd.aware, XA_ATOM, 32, PROP_MODE_REPLACE, (&version as *const c_long).cast(), 1)
        };
    }

    /// A client message with an XDND type. Returns false for other messages.
    pub(super) fn on_dnd_message(&mut self, xwin: XID, c: &XClientMessageEvent) -> bool {
        let d = &self.dnd;
        let t = c.message_type;
        if d.is_target_message(t) {
            self.on_target_message(xwin, t, &c.data);
            true
        } else if d.is_source_message(t) {
            self.on_source_message(t, &c.data);
            true
        } else {
            false
        }
    }

    // -- target -------------------------------------------------------------

    fn on_target_message(&mut self, xwin: XID, t: Atom, data: &Data) {
        let Some(i) = self.windows.iter().position(|w| w.window == xwin) else { return };
        let window = self.windows[i].id;
        if t == self.dnd.enter {
            let e = xdnd::parse_enter(data);
            let atoms = if e.more_types {
                self.get_property(e.source, self.dnd.type_list, false).map(|p| p.longs()).unwrap_or_default()
            } else {
                e.types.clone()
            };
            let types = atoms.into_iter().take(MAX_TYPES).filter(|&a| a != 0).map(|a| (a, self.atom_name(a))).collect();
            if let Some(old) = self.drop_in.take()
                && old.entered
            {
                self.events.push(Event::DragLeave { window: old.window });
            }
            trace!("x11: drag enters window {} (version {})", window.0, e.version);
            self.drop_in = Some(DropIn {
                source: e.source,
                xwin,
                window,
                version: e.version.min(VERSION),
                types,
                entered: false,
                pos: (0.0, 0.0),
                source_action: DragAction::Copy,
                sent: None,
            });
            return;
        }
        let Some(drop) = self.drop_in.as_mut().filter(|d| d.source == data[0] as XID && d.xwin == xwin) else { return };
        if t == self.dnd.position {
            let p = xdnd::parse_position(data);
            let (x, y) = self.to_window(xwin, p.x, p.y);
            let drop = self.drop_in.as_mut().unwrap();
            drop.pos = (x, y);
            drop.source_action = if drop.version >= 2 { self.dnd.action(p.action) } else { DragAction::Copy };
            drop.sent = None; // every position gets a status
            if drop.entered {
                self.events.push(Event::DragMove { window, x, y });
            } else {
                drop.entered = true;
                let mimes = drop.types.iter().map(|(_, n)| n.clone()).collect();
                self.events.push(Event::DragEnter { window, x, y, mimes });
            }
            self.send_status();
        } else if t == self.dnd.leave {
            let entered = drop.entered;
            self.drop_in = None;
            if entered {
                self.events.push(Event::DragLeave { window });
            }
        } else if t == self.dnd.drop {
            let time = if drop.version >= 1 { xdnd::parse_drop_time(data) as c_ulong } else { self.last_time };
            let drop = self.drop_in.take().unwrap();
            match self.accepted(&drop) {
                Some((pick, action)) => {
                    let atom_action = self.dnd.action_atom(action);
                    let (x, y) = drop.pos;
                    let answer = Answer::Drop { window, x, y, action, mime: pick.mime, text: pick.text };
                    let done = DropDone { target: xwin, source: drop.source, action: atom_action };
                    self.request_drop(pick.offer, time, answer, done);
                }
                None => {
                    self.send_finished(&DropDone { target: xwin, source: drop.source, action: 0 }, false);
                    self.events.push(Event::DragLeave { window });
                }
            }
        }
    }

    /// Root coordinates to logical coordinates in a window.
    fn to_window(&self, xwin: XID, rx: i32, ry: i32) -> (f32, f32) {
        let (mut x, mut y, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
        // SAFETY: open display, live windows, valid out pointers.
        unsafe { (self.x.XTranslateCoordinates)(self.display, self.root, xwin, rx, ry, &mut x, &mut y, &mut child) };
        (x as f32 / self.scale, y as f32 / self.scale)
    }

    /// What the window accepted that the drag offers: the offered type and
    /// the action. `Move` becomes `Copy` when the source asks for a copy.
    fn accepted(&self, drop: &DropIn) -> Option<(crate::backend::clipboard::Pick<Atom>, DragAction)> {
        let w = self.windows.iter().find(|w| w.id == drop.window)?;
        let (mime, action) = w.accept.as_ref()?;
        let offers: Vec<(Atom, String)> = drop.types.clone();
        let p = pick(&offers, |o| o.1.as_str(), &Want::Mimes(vec![mime.clone()]))?;
        let action = if *action == DragAction::Move && drop.source_action == DragAction::Copy { DragAction::Copy } else { *action };
        Some((crate::backend::clipboard::Pick { offer: p.offer.0, mime: p.mime, text: p.text }, action))
    }

    /// Sends the status of the running drop when it changed.
    pub(super) fn send_status(&mut self) {
        let Some(drop) = &self.drop_in else { return };
        if !drop.entered {
            return;
        }
        let now = match self.accepted(drop) {
            Some((_, action)) => (true, self.dnd.action_atom(action)),
            None => (false, 0),
        };
        if drop.sent == Some(now) {
            return;
        }
        let (source, xwin) = (drop.source, drop.xwin);
        self.send_dnd(source, self.dnd.status, xdnd::status(xwin, now.0, now.1));
        if let Some(d) = &mut self.drop_in {
            d.sent = Some(now);
        }
    }

    pub(super) fn send_finished(&self, done: &DropDone, accepted: bool) {
        self.send_dnd(done.source, self.dnd.finished, xdnd::finished(done.target, accepted, done.action));
    }

    /// A window closed: forget a drop over it.
    pub(super) fn forget_dnd(&mut self, window: WindowId) {
        if self.drop_in.as_ref().is_some_and(|d| d.window == window) {
            self.drop_in = None;
        }
        if self.drag_out.as_ref().is_some_and(|d| d.window == window) {
            self.end_drag(None);
        }
    }

    // -- source -------------------------------------------------------------

    pub(super) fn start_drag(&mut self, window: WindowId, data: MimeData, actions: &[DragAction]) {
        if self.buttons == 0 || self.drag_out.is_some() || data.is_empty() {
            trace!("x11: start_drag ignored (no button held, or a drag runs)");
            return;
        }
        let Some(i) = self.windows.iter().position(|w| w.id == window) else { return };
        let xwin = self.windows[i].window;
        let types: Vec<Atom> = offer_targets(&data).iter().map(|n| self.atom(n)).collect();
        if !self.own(DND, self.dnd.selection, Some(data)) {
            return;
        }
        let cursor = self.cursor(CursorIcon::Grabbing);
        let list: Vec<c_long> = types.iter().map(|&a| a as c_long).collect();
        // SAFETY: open display, our window; the list lives across the call.
        let grabbed = unsafe {
            (self.x.XChangeProperty)(self.display, xwin, self.dnd.type_list, XA_ATOM, 32, PROP_MODE_REPLACE, list.as_ptr().cast(), list.len() as c_int);
            let mask = (BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK) as c_uint;
            let g = (self.x.XGrabPointer)(self.display, xwin, 0, mask, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0, cursor, self.last_time);
            (self.x.XGrabKeyboard)(self.display, xwin, 0, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, self.last_time);
            g
        };
        if grabbed != GRAB_SUCCESS {
            trace!("x11: start_drag: pointer grab failed ({grabbed})");
        }
        trace!("x11: drag out of window {} with {} types", window.0, types.len());
        self.drag_out = Some(DragOut {
            window,
            xwin,
            actions: actions.to_vec(),
            types,
            target: None,
            accepted: None,
            waiting: false,
            pending: None,
            dropped: None,
        });
        self.flush();
    }

    /// Pointer and key events of the source window during a drag. Returns
    /// true when the event belonged to the drag.
    ///
    /// SAFETY: `ev` was filled by XNextEvent.
    pub(super) unsafe fn drag_event(&mut self, ev: &mut XEvent) -> bool {
        let Some(d) = &self.drag_out else { return false };
        // SAFETY: the union is read as the type of the event.
        unsafe {
            if ev.any.window != d.xwin || d.dropped.is_some() {
                return false;
            }
            match ev.type_ {
                MOTION_NOTIFY => {
                    let k = ev.key;
                    self.drag_motion(k.x_root, k.y_root, k.time);
                }
                BUTTON_RELEASE => {
                    let k = ev.key;
                    self.last_time = k.time;
                    self.drag_release(k.time);
                }
                KEY_PRESS => {
                    if (self.x.XLookupKeysym)(&mut ev.key, 0) == XK_ESCAPE {
                        self.drag_cancel();
                    }
                }
                BUTTON_PRESS | KEY_RELEASE | ENTER_NOTIFY | LEAVE_NOTIFY => {}
                _ => return false,
            }
        }
        true
    }

    /// The `XdndAware` window under root (x, y) and its version.
    fn find_target(&self, rx: i32, ry: i32) -> Option<(XID, u32)> {
        let mut win = self.root;
        // a few levels: root, WM frame, client (and nested frames)
        for _ in 0..8 {
            let (mut x, mut y, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
            // SAFETY: open display, valid out pointers.
            let ok = unsafe { (self.x.XTranslateCoordinates)(self.display, self.root, win, rx, ry, &mut x, &mut y, &mut child) };
            if ok == 0 || child == 0 {
                return None;
            }
            win = child;
            if let Some(p) = self.get_property(win, self.dnd.aware, false)
                && let Some(&v) = p.longs().first()
                && p.kind == XA_ATOM
            {
                return Some((win, (v as u32).min(VERSION)));
            }
        }
        None
    }

    fn drag_motion(&mut self, rx: i32, ry: i32, time: c_ulong) {
        let target = self.find_target(rx, ry);
        let Some(d) = &self.drag_out else { return };
        let (xwin, old) = (d.xwin, d.target);
        if target.map(|t| t.0) != old.map(|t| t.0) {
            if let Some((w, _)) = old {
                self.send_dnd(w, self.dnd.leave, xdnd::leave(xwin));
            }
            if let Some((w, version)) = target {
                let types = self.drag_out.as_ref().map(|d| d.types.clone()).unwrap_or_default();
                self.send_dnd(w, self.dnd.enter, xdnd::enter(xwin, version, &types));
            }
            let d = self.drag_out.as_mut().unwrap();
            (d.target, d.accepted, d.waiting) = (target, None, false);
        }
        let d = self.drag_out.as_mut().unwrap();
        if d.target.is_none() {
            return;
        }
        if d.waiting {
            d.pending = Some((rx, ry, time));
        } else {
            self.send_position(rx, ry, time);
        }
    }

    fn send_position(&mut self, rx: i32, ry: i32, time: c_ulong) {
        let Some(d) = &mut self.drag_out else { return };
        let Some((w, _)) = d.target else { return };
        d.waiting = true;
        d.pending = None;
        let action = self.dnd.action_atom(d.actions.first().copied().unwrap_or(DragAction::Copy));
        let xwin = d.xwin;
        self.send_dnd(w, self.dnd.position, xdnd::position(xwin, rx, ry, time, action));
    }

    fn drag_release(&mut self, time: c_ulong) {
        self.ungrab_drag();
        let Some(d) = &mut self.drag_out else { return };
        match (d.target, d.accepted) {
            (Some((w, _)), Some(_)) => {
                d.dropped = Some(Instant::now() + PASTE_TIMEOUT);
                let xwin = d.xwin;
                self.send_dnd(w, self.dnd.drop, xdnd::drop(xwin, time));
            }
            _ => self.drag_cancel(),
        }
    }

    fn drag_cancel(&mut self) {
        if let Some(d) = &self.drag_out
            && let Some((w, _)) = d.target
        {
            let xwin = d.xwin;
            self.send_dnd(w, self.dnd.leave, xdnd::leave(xwin));
        }
        self.end_drag(None);
    }

    fn ungrab_drag(&self) {
        // SAFETY: open display.
        unsafe {
            (self.x.XUngrabPointer)(self.display, self.last_time);
            (self.x.XUngrabKeyboard)(self.display, self.last_time);
        }
        self.flush();
    }

    /// Ends our drag: `DragEnded` for the app.
    fn end_drag(&mut self, action: Option<DragAction>) {
        let Some(d) = self.drag_out.take() else { return };
        if d.dropped.is_none() {
            self.ungrab_drag();
        }
        self.buttons = 0;
        self.owned[DND] = None;
        trace!("x11: drag out ended: {action:?}");
        self.events.push(Event::DragEnded { window: d.window, action });
    }

    fn on_source_message(&mut self, t: Atom, data: &Data) {
        let Some(d) = &mut self.drag_out else { return };
        let Some((target, version)) = d.target else { return };
        if t == self.dnd.status {
            let s = xdnd::parse_status(data);
            if s.target != target {
                return;
            }
            d.waiting = false;
            d.accepted = s.accept.then(|| self.dnd.action(s.action));
            if let Some((x, y, time)) = d.pending
                && d.dropped.is_none()
            {
                self.send_position(x, y, time);
            }
        } else if t == self.dnd.finished {
            let f = xdnd::parse_finished(data);
            if f.target != target || d.dropped.is_none() {
                return;
            }
            let action = if version >= 5 { f.accepted.then(|| self.dnd.action(f.action)) } else { d.accepted };
            self.end_drag(action);
        }
    }

    /// When a dropped drag gives up waiting for `XdndFinished`.
    pub(super) fn drag_deadline(&self) -> Option<Instant> {
        self.drag_out.as_ref().and_then(|d| d.dropped)
    }

    pub(super) fn expire_drag(&mut self, now: Instant) {
        if self.drag_deadline().is_some_and(|t| now >= t) {
            self.end_drag(None);
        }
    }
}
