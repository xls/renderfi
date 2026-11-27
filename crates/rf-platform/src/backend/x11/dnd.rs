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
//! look for the `XdndAware` window under the pointer (or its `XdndProxy`)
//! and send it enter, position and leave. The action follows the modifier
//! keys (`clipboard::drag_action`: Shift moves, Ctrl copies), and a new
//! position is sent when they change. The button release drops (if the
//! target accepted) and `XdndFinished` ends the drag with `DragEnded`.
//! Escape cancels. The source window gets no pointer events meanwhile.
//! Calls on other apps' windows are trapped (`Conn::trap`): such a window
//! can go away at any time.
//!
//! The drag icon is a small override-redirect window that follows the
//! pointer. Its picture is the window's background pixmap, so the server
//! redraws it without us. It has an empty input shape (SHAPE extension,
//! libXext), so it never hides the window under the pointer; without
//! SHAPE it keeps out from under the pointer.

use std::ffi::{c_int, c_long, c_uint, c_ulong};
use rf_util::time::Instant;

use super::ffi::*;
use super::selection::{DND, DropDone};
use super::xdnd::{self, Data, MAX_TYPES, VERSION};
use super::{Conn, x_mods};
use crate::backend::clipboard::{Answer, PASTE_TIMEOUT, Want, drag_action, offer_targets, pick};
use crate::backend::trace;
use crate::{CursorIcon, DragAction, DragIcon, Event, MimeData, Modifiers, WindowId};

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

/// The window a drag is over.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    /// The `XdndAware` window under the pointer.
    window: XID,
    version: u32,
    /// Where the messages go: `window`, or its `XdndProxy`.
    to: XID,
}

/// The drag icon window.
struct IconWin {
    window: XID,
    pixmap: XID,
    hotspot: (i32, i32),
}

/// A drag we started.
pub struct DragOut {
    window: WindowId,
    xwin: XID,
    actions: Vec<DragAction>,
    types: Vec<Atom>,
    target: Option<Target>,
    /// The modifier keys held: they choose the action.
    mods: Modifiers,
    /// The last pointer position (root, time).
    pointer: (i32, i32, c_ulong),
    icon: Option<IconWin>,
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
    /// Sends an XDND message to window `to`. `window` is the message's
    /// window field: the same, except for a proxy target.
    fn send_dnd(&self, to: XID, window: XID, message: Atom, data: Data) {
        let mut ev = XEvent { pad: [0; 24] };
        ev.client = XClientMessageEvent {
            any: XAnyEvent { type_: CLIENT_MESSAGE, serial: 0, send_event: 1, display: self.display, window },
            message_type: message,
            format: 32,
            data,
        };
        // The other app may be gone: then the send fails, and the drag
        // goes on (a status or finished never comes; timeouts end it).
        // SAFETY: open display, a complete event.
        if self.trap(|| unsafe { (self.x.XSendEvent)(self.display, to, 0, 0, &mut ev) }).is_none() {
            trace!("x11: window {to:#x} is gone");
        }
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
        self.send_dnd(source, source, self.dnd.status, xdnd::status(xwin, now.0, now.1));
        if let Some(d) = &mut self.drop_in {
            d.sent = Some(now);
        }
    }

    pub(super) fn send_finished(&self, done: &DropDone, accepted: bool) {
        self.send_dnd(done.source, done.source, self.dnd.finished, xdnd::finished(done.target, accepted, done.action));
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

    pub(super) fn start_drag(&mut self, window: WindowId, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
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
        let pointer = (self.last_root.0, self.last_root.1, self.last_time);
        let icon = icon.and_then(|icon| self.create_drag_icon(icon, (pointer.0, pointer.1)));
        trace!("x11: drag out of window {} with {} types (icon: {})", window.0, types.len(), icon.is_some());
        self.drag_out = Some(DragOut {
            window,
            xwin,
            actions: actions.to_vec(),
            types,
            target: None,
            mods: self.last_mods,
            pointer,
            icon,
            accepted: None,
            waiting: false,
            pending: None,
            dropped: None,
        });
        self.flush();
    }

    /// The icon window of a drag, placed for the pointer at root `at`.
    /// The pixels are device pixels (X11 does not scale windows).
    fn create_drag_icon(&mut self, icon: &DragIcon, at: (i32, i32)) -> Option<IconWin> {
        let (w, h) = (icon.width, icon.height);
        if w == 0 || h == 0 || w > 1024 || h > 1024 || icon.pixels.len() < (w * h) as usize {
            return None;
        }
        let (x, y) = xdnd::icon_position(at, icon.hotspot, self.xext.is_some());
        let (kind, dnd) = (self.atom("_NET_WM_WINDOW_TYPE"), self.atom("_NET_WM_WINDOW_TYPE_DND"));
        // SAFETY: open display. The pixmap and the window have our visual's
        // depth; the pixels were checked to fill w x h above. Every pointer
        // passed points at a local that lives across its call.
        unsafe {
            let pixmap = (self.x.XCreatePixmap)(self.display, self.root, w, h, self.depth as c_uint);
            let gc = (self.x.XCreateGC)(self.display, pixmap, 0, std::ptr::null_mut());
            let put = self.put_pixels(pixmap, gc, &icon.pixels, w, h, w);
            (self.x.XFreeGC)(self.display, gc);
            if put.is_err() {
                (self.x.XFreePixmap)(self.display, pixmap);
                return None;
            }
            let mut attrs: XSetWindowAttributes = std::mem::zeroed();
            attrs.background_pixmap = pixmap;
            attrs.border_pixel = 0;
            attrs.override_redirect = 1;
            attrs.colormap = self.colormap;
            let mut mask = CW_BACK_PIXMAP | CW_BORDER_PIXEL | CW_OVERRIDE_REDIRECT;
            if self.colormap != 0 {
                mask |= CW_COLORMAP;
            }
            let window = (self.x.XCreateWindow)(self.display, self.root, x, y, w, h, 0, self.depth, INPUT_OUTPUT, self.visual, mask, &mut attrs);
            if window == 0 {
                (self.x.XFreePixmap)(self.display, pixmap);
                return None;
            }
            if let Some(xext) = &self.xext {
                // no rectangles: the window takes no pointer input at all
                (xext.XShapeCombineRectangles)(self.display, window, SHAPE_INPUT, 0, 0, std::ptr::null_mut(), 0, SHAPE_SET, SHAPE_UNSORTED);
            }
            let dnd = dnd as c_long;
            (self.x.XChangeProperty)(self.display, window, kind, XA_ATOM, 32, PROP_MODE_REPLACE, (&dnd as *const c_long).cast(), 1);
            (self.x.XMapWindow)(self.display, window);
            Some(IconWin { window, pixmap, hotspot: icon.hotspot })
        }
    }

    fn destroy_drag_icon(&mut self) {
        let Some(icon) = self.drag_out.as_mut().and_then(|d| d.icon.take()) else { return };
        // SAFETY: our own window and pixmap, freed once.
        unsafe {
            (self.x.XDestroyWindow)(self.display, icon.window);
            (self.x.XFreePixmap)(self.display, icon.pixmap);
        }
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
                    self.set_drag_mods(x_mods(k.state), false);
                    self.drag_motion(k.x_root, k.y_root, k.time);
                }
                BUTTON_RELEASE => {
                    let k = ev.key;
                    self.last_time = k.time;
                    self.drag_release(k.time);
                }
                KEY_PRESS | KEY_RELEASE => {
                    let pressed = ev.type_ == KEY_PRESS;
                    // `state` is from before this key: add or take off the key itself
                    let mut mods = x_mods(ev.key.state);
                    match (self.x.XLookupKeysym)(&mut ev.key, 0) {
                        XK_ESCAPE if pressed => self.drag_cancel(),
                        XK_SHIFT_L | XK_SHIFT_R => mods.shift = pressed,
                        XK_CONTROL_L | XK_CONTROL_R => mods.ctrl = pressed,
                        _ => {}
                    }
                    self.set_drag_mods(mods, true);
                }
                BUTTON_PRESS | ENTER_NOTIFY | LEAVE_NOTIFY => {}
                _ => return false,
            }
        }
        true
    }

    /// New modifier keys during our drag. With `resend` a changed action
    /// goes to the target at once (for a key alone; a move sends anyway).
    fn set_drag_mods(&mut self, mods: Modifiers, resend: bool) {
        let Some(d) = &mut self.drag_out else { return };
        let before = drag_action(d.mods, &d.actions);
        d.mods = mods;
        if resend && d.dropped.is_none() && drag_action(mods, &d.actions) != before {
            let (x, y, time) = d.pointer;
            self.drag_motion(x, y, time);
        }
    }

    /// The first window of a `WINDOW` property, or 0.
    fn window_property(&self, window: XID, property: Atom) -> XID {
        self.get_property(window, property, false)
            .filter(|p| p.kind == XA_WINDOW)
            .and_then(|p| p.longs().first().copied())
            .unwrap_or(0)
    }

    /// The drop target for `window` when it (or its proxy) is `XdndAware`.
    /// Call it inside `trap`: the windows belong to other apps.
    fn aware_target(&self, window: XID) -> Option<Target> {
        let proxy = self.window_property(window, self.dnd.proxy);
        let to = if proxy == 0 { window } else { xdnd::proxy_target(window, proxy, self.window_property(proxy, self.dnd.proxy)) };
        let p = self.get_property(to, self.dnd.aware, false).filter(|p| p.kind == XA_ATOM)?;
        let version = (*p.longs().first()? as u32).min(VERSION);
        Some(Target { window, version, to })
    }

    /// The drop target under root (x, y): the first `XdndAware` window
    /// from the top-level down, else the root window's proxy (a desktop).
    fn find_target(&self, rx: i32, ry: i32) -> Option<Target> {
        self.trap(|| {
            let mut win = self.root;
            // a few levels: root, WM frame, client (and nested frames)
            for _ in 0..8 {
                let (mut x, mut y, mut child) = (0 as c_int, 0 as c_int, 0 as XID);
                // SAFETY: open display, valid out pointers.
                let ok = unsafe { (self.x.XTranslateCoordinates)(self.display, self.root, win, rx, ry, &mut x, &mut y, &mut child) };
                if ok == 0 || child == 0 {
                    break;
                }
                win = child;
                if let Some(t) = self.aware_target(win) {
                    return Some(t);
                }
            }
            self.aware_target(self.root)
        })
        .flatten()
    }

    fn drag_motion(&mut self, rx: i32, ry: i32, time: c_ulong) {
        let target = self.find_target(rx, ry);
        let shaped = self.xext.is_some();
        let Some(d) = &mut self.drag_out else { return };
        d.pointer = (rx, ry, time);
        if let Some(icon) = &d.icon {
            let (x, y) = xdnd::icon_position((rx, ry), icon.hotspot, shaped);
            // SAFETY: open display, our own icon window.
            unsafe { (self.x.XMoveWindow)(self.display, icon.window, x, y) };
        }
        let (xwin, old) = (d.xwin, d.target);
        if target != old {
            if let Some(t) = old {
                self.send_dnd(t.to, t.window, self.dnd.leave, xdnd::leave(xwin));
            }
            if let Some(t) = target {
                let types = self.drag_out.as_ref().map(|d| d.types.clone()).unwrap_or_default();
                self.send_dnd(t.to, t.window, self.dnd.enter, xdnd::enter(xwin, t.version, &types));
            }
            let d = self.drag_out.as_mut().unwrap();
            (d.target, d.accepted, d.waiting) = (target, None, false);
        }
        let d = self.drag_out.as_mut().unwrap();
        if d.target.is_none() {
            self.flush();
        } else if d.waiting {
            d.pending = Some((rx, ry, time));
            self.flush();
        } else {
            self.send_position(rx, ry, time);
        }
    }

    fn send_position(&mut self, rx: i32, ry: i32, time: c_ulong) {
        let Some(d) = &mut self.drag_out else { return };
        let Some(t) = d.target else { return };
        d.waiting = true;
        d.pending = None;
        let action = self.dnd.action_atom(drag_action(d.mods, &d.actions));
        let xwin = d.xwin;
        self.send_dnd(t.to, t.window, self.dnd.position, xdnd::position(xwin, rx, ry, time, action));
    }

    fn drag_release(&mut self, time: c_ulong) {
        self.ungrab_drag();
        self.destroy_drag_icon();
        let Some(d) = &mut self.drag_out else { return };
        match (d.target, d.accepted) {
            (Some(t), Some(_)) => {
                d.dropped = Some(Instant::now() + PASTE_TIMEOUT);
                let xwin = d.xwin;
                self.send_dnd(t.to, t.window, self.dnd.drop, xdnd::drop(xwin, time));
            }
            _ => self.drag_cancel(),
        }
    }

    fn drag_cancel(&mut self) {
        if let Some(d) = &self.drag_out
            && let Some(t) = d.target
        {
            let xwin = d.xwin;
            self.send_dnd(t.to, t.window, self.dnd.leave, xdnd::leave(xwin));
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
        self.destroy_drag_icon();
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
        let Some(target) = d.target else { return };
        if t == self.dnd.status {
            let s = xdnd::parse_status(data);
            if s.target != target.window {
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
            if f.target != target.window || d.dropped.is_none() {
                return;
            }
            let action = if target.version >= 5 { f.accepted.then(|| self.dnd.action(f.action)) } else { d.accepted };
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
